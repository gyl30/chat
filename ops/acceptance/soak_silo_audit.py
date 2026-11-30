"""Read-only S3 HEAD and SQLite checks for one object on the owned backend Guest."""

import argparse
import json
import os
from pathlib import Path
import re
import sqlite3
import time

import boto3
from botocore.config import Config
from botocore.exceptions import ClientError


def head(endpoint, key, env):
    user = env[b"SILO_ROOT_USER"].decode()
    secret = env[b"SILO_ROOT_PASSWORD"].decode()
    if user != "chat-soak" or not re.fullmatch(r"[0-9a-f]{48}", secret) or not re.fullmatch(r"127\.0\.0\.1:[0-9]{1,5}", endpoint):
        raise ValueError("unexpected stage Silo audit configuration")
    client = boto3.client("s3", endpoint_url="http://" + endpoint, region_name="us-east-1",
                          aws_access_key_id=user, aws_secret_access_key=secret,
                          config=Config(connect_timeout=3, read_timeout=3, retries={"total_max_attempts": 1}, proxies={},
                                        s3={"addressing_style": "path"}))
    try:
        result = client.head_object(Bucket="chat-soak", Key=key)
        return result["ResponseMetadata"]["HTTPStatusCode"], result["ContentLength"]
    except ClientError as error:
        status = error.response["ResponseMetadata"]["HTTPStatusCode"]
        if status != 404:
            raise ValueError(f"Silo HEAD did not establish presence or absence: HTTP {status}") from None
        return 404, None


def observe(root, silo, endpoint, filename, key):
    # These belong to the same ordinary Guest user and stage; never export the
    # Silo environment, access token, endpoint request URL, or object payload.
    pid = int((root / "ready").read_text().split()[1])
    process = Path("/proc") / str(pid)
    cmdline = (process / "cmdline").read_bytes().split(b"\0")
    if not (process / "exe").samefile(silo) or os.fsencode(root / "silo") not in cmdline:
        raise ValueError("ready PID does not belong to the stage Silo daemon")
    env = dict(field.split(b"=", 1) for field in (process / "environ").read_bytes().split(b"\0") if b"=" in field)
    conn = sqlite3.connect((root / "chat.sqlite").as_uri() + "?mode=ro", uri=True, timeout=5)
    try:
        conn.execute("BEGIN")
        if key is None:
            candidates = conn.execute("SELECT object_key FROM files WHERE filename=?", (filename,)).fetchall()
            if not candidates:
                return {"utc": time.time(), "phase": "not_published"}
            if len(candidates) != 1:
                raise ValueError("unexpected number of lifecycle objects")
            key = candidates[0][0]
        row = conn.execute("SELECT filename,size,checksum FROM files WHERE object_key=?", (key,)).fetchone()
        counts = {name: conn.execute(f"SELECT count(*) FROM {table} WHERE object_key=?", (key,)).fetchone()[0]
                  for name, table in (("direct", "message_attachments"), ("bundle", "bundle_items"), ("cleanup", "attachment_cleanup"))}
    finally:
        conn.close()
    status, size = head(endpoint, key, env)
    if not (process / "exe").samefile(silo):
        raise ValueError("Silo identity changed during observation")
    return {"utc": time.time(), "key": key, "file": row, "counts": counts, "head_status": status, "head_size": size}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("silo", type=Path)
    parser.add_argument("endpoint")
    parser.add_argument("filename")
    parser.add_argument("--key")
    args = parser.parse_args()
    print(json.dumps(observe(args.root, args.silo, args.endpoint, args.filename, args.key)))
