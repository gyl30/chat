import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

from isolated import chat, port

STORAGE = dict(
    CHAT_S3_ENDPOINT="127.0.0.1:1",
    CHAT_S3_BUCKET="isolated",
    CHAT_S3_ACCESS_KEY="local",
    CHAT_S3_SECRET_KEY="local",
    CHAT_S3_HTTPS="0",
)


def content(db):
    with sqlite3.connect(db) as conn:
        return conn.execute("PRAGMA user_version").fetchone()[0], list(conn.iterdump())


def refuse(db, version):
    with sqlite3.connect(db) as conn:
        conn.execute(f"PRAGMA user_version={version}")
    before = content(db)
    server = os.environ.get("CHAT_TEST_SERVER", "build/server")
    result = subprocess.run(
        [server, str(port()), "8", str(db)], env=dict(os.environ, **STORAGE), capture_output=True, text=True, timeout=20
    )
    output = result.stdout + result.stderr
    assert result.returncode != 0 and f"version {version}, reset the database" in output, result
    assert content(db) == before


def main(root):
    db = root / "chat.sqlite3"
    with chat(db, STORAGE):
        pass
    current, _ = content(db)
    for version in (0, current - 1, current + 1):
        refuse(db, version)
    with sqlite3.connect(db) as conn:
        conn.execute(f"PRAGMA user_version={current}")
    with chat(db, STORAGE):
        pass
    print("PASS databases of another schema version are refused without changes")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-schema-") as directory:
        main(Path(directory))
