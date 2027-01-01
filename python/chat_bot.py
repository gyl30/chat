import http.client
import json
import os
from pathlib import Path
import secrets
from urllib.parse import urlencode, urlsplit


_MAX_RESPONSE = 8 * 1024 * 1024
_MAX_ID = 2**63 - 1


class BotError(Exception):
    def __init__(self, status: int, code: str | None):
        self.status = status
        self.code = code
        super().__init__(f"Bot API 请求失败，HTTP {status}")


def _integer(name, value, low=1, high=_MAX_ID):
    if type(value) is not int or not low <= value <= high:
        raise ValueError(f"{name} 必须是 {low} 到 {high} 之间的整数")
    return value


def _visible(value):
    return isinstance(value, str) and bool(value) and all("!" <= c <= "~" for c in value)


def _response(response):
    raw = response.read(_MAX_RESPONSE + 1)
    if len(raw) > _MAX_RESPONSE:
        raise ValueError("Bot API 响应过大")
    try:
        data = json.loads(raw)
    except (ValueError, RecursionError):
        data = None
    if not 200 <= response.status < 300 or not isinstance(data, dict) or data.get("ok") is not True:
        code = data.get("error") if isinstance(data, dict) else None
        raise BotError(response.status, code if isinstance(code, str) else None)
    return data


def _parts(source, size, head, tail):
    yield head
    while size:
        chunk = source.read(min(size, 128 * 1024))
        if not chunk:
            raise OSError("上传期间附件被截短")
        size -= len(chunk)
        yield chunk
    yield tail


class Bot:
    def __init__(self, url: str, token: str):
        origin = urlsplit(url)
        if (origin.scheme not in ("http", "https") or not origin.hostname or origin.username is not None
                or origin.path not in ("", "/") or "?" in url or "#" in url or "\\" in url
                or any(c.isspace() or ord(c) < 32 for c in url) or origin.port == 0):
            raise ValueError("CHAT_BOT_URL 应为不带路径和凭据的 HTTP(S) 根地址")
        if not _visible(token):
            raise ValueError("无效的 CHAT_BOT_TOKEN")
        self._origin = origin
        self._token = token

    @classmethod
    def from_env(cls):
        return cls(os.environ["CHAT_BOT_URL"], os.environ["CHAT_BOT_TOKEN"])

    def _request(self, method, *, body=None, conversation=None, key=None, boundary=None, length=None):
        headers = {"Authorization": f"Bearer {self._token}"}
        if conversation is not None:
            headers["X-Chat-Conversation"] = str(_integer("conversation", conversation))
        if key is not None:
            if not _visible(key) or len(key) > 128:
                raise ValueError("无效的 Idempotency-Key")
            headers["Idempotency-Key"] = key
        if boundary is not None:
            headers["Content-Type"] = f"multipart/form-data; boundary={boundary}"
            headers["Content-Length"] = str(length)
        elif body is not None:
            headers["Content-Type"] = "application/json"
            body = json.dumps(body, ensure_ascii=False, separators=(",", ":")).encode()
        transport = http.client.HTTPSConnection if self._origin.scheme == "https" else http.client.HTTPConnection
        conn = transport(self._origin.hostname, self._origin.port, timeout=1800 if boundary else 45)
        try:
            verb = "GET" if body is None else "POST"
            conn.request(verb, "/api/v1/bot/" + method, body, headers)
            with conn.getresponse() as response:
                data = _response(response)
        finally:
            conn.close()
        if method in ("sendMessage", "editMessage", "sendPhoto", "sendDocument"):
            _integer("message_id", data.get("message_id"))
        return data

    def me(self) -> dict:
        return self._request("getMe")

    def receive(self, *, offset: int = 0, timeout: int = 0, scope: str | None = None) -> dict:
        query = {"offset": _integer("offset", offset, 0), "timeout": _integer("timeout", timeout, 0, 30)}
        if scope is not None:
            if scope != "all":
                raise ValueError("scope 仅支持 all")
            query["scope"] = scope
        return self._request("getUpdates?" + urlencode(query))

    def get_file(self, message_id: int) -> dict:
        return self._request(f"getFile?message_id={_integer('message_id', message_id)}")

    def typing(self, typing: bool, *, conversation: int | None = None) -> dict:
        return self._request("sendChatAction", body={"typing": typing}, conversation=conversation)

    def send(self, text: str, *, markdown: bool = False, conversation: int | None = None,
             reply_to: int | None = None, key: str | None = None) -> dict:
        body = {"text": text, "markdown": markdown}
        if reply_to is not None:
            body["reply_to"] = _integer("reply_to", reply_to)
        return self._request("sendMessage", body=body, conversation=conversation, key=key)

    def edit(self, message_id: int, text: str, *, markdown: bool = False, conversation: int | None = None) -> dict:
        body = {"message_id": _integer("message_id", message_id), "text": text, "markdown": markdown}
        return self._request("editMessage", body=body, conversation=conversation)

    def file(self, path: str | Path, *, caption: str | None = None, conversation: int | None = None,
             reply_to: int | None = None, key: str | None = None) -> dict:
        return self._upload("sendDocument", "file", Path(path), caption, conversation, reply_to, key)

    def photo(self, path: str | Path, *, caption: str | None = None, conversation: int | None = None,
              reply_to: int | None = None, key: str | None = None) -> dict:
        return self._upload("sendPhoto", "image", Path(path), caption, conversation, reply_to, key)

    def _upload(self, method, field, path, caption, conversation, reply_to, key):
        if not path.is_file() or any(c in '"\\' or ord(c) < 32 for c in path.name):
            raise ValueError("附件必须是文件名有效的普通文件")
        boundary = secrets.token_hex(24)
        part = f'--{boundary}\r\nContent-Disposition: form-data; name='
        head = ""
        if caption is not None:
            head += f'{part}"caption"\r\n\r\n{caption}\r\n'
        if reply_to is not None:
            head += f'{part}"reply_to"\r\n\r\n{_integer("reply_to", reply_to)}\r\n'
        head += f'{part}"{field}"; filename="{path.name}"\r\nContent-Type: application/octet-stream\r\n\r\n'
        head = head.encode()
        tail = f"\r\n--{boundary}--\r\n".encode()
        with path.open("rb") as source:
            size = os.fstat(source.fileno()).st_size
            return self._request(method, body=_parts(source, size, head, tail), conversation=conversation,
                                 key=key, boundary=boundary, length=len(head) + size + len(tail))
