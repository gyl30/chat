import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ("src", "client/src", "client/include", "qt/src", "ops/acceptance")
EXCEPTION_ALLOWED = {("client/src/websocket.cpp", "try"): 1, ("client/src/websocket.cpp", "catch"): 1}


def code_and_comments(text):
    code = []
    comments = []
    i = 0
    line = 1
    n = len(text)
    while i < n:
        c = text[i]
        if c == "\n":
            line += 1
            code.append(c)
            i += 1
        elif text.startswith("//", i) or text.startswith("/*", i):
            comments.append(line)
            end = text.find("\n", i) if text.startswith("//", i) else text.find("*/", i) + 2
            end = n if end <= 1 else end
            line += text.count("\n", i, end)
            code.append("\n" * text.count("\n", i, end))
            i = end
        elif c == "R" and text.startswith('"', i + 1) and not (i and (text[i - 1].isalnum() or text[i - 1] == "_")):
            delimiter = text[i + 2 : text.index("(", i + 2)]
            end = text.index(")" + delimiter + '"', i) + len(delimiter) + 2
            line += text.count("\n", i, end)
            code.append(' ""' + "\n" * text.count("\n", i, end))
            i = end
        elif c in "\"'" and not (c == "'" and i and text[i - 1].isalnum()):
            j = i + 1
            while j < n and text[j] != c:
                j += 2 if text[j] == "\\" else 1
            code.append(c + c)
            i = j + 1
        else:
            code.append(c)
            i += 1
    return "".join(code), comments


def files():
    listed = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "--", *SOURCES],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    ).stdout.split()
    return sorted(p for p in listed if p.endswith((".cpp", ".hpp", ".h")) and (ROOT / p).exists())


def documented():
    problems = []
    server = "\n".join(p.read_text(encoding="utf-8") for d in ("src", "client/include") for p in (ROOT / d).rglob("*.[ch]pp"))
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    for method in re.findall(r"^\| `([a-z_]+)` \|", readme, re.M):
        if f'"{method}"' not in server:
            problems.append(f"README.md: 协议表中的 {method} 不在服务端实现中")
    for code in set(re.findall(r"-32\d{3}", readme)):
        if code not in server and code[1:] not in server:
            problems.append(f"README.md: 错误码 {code} 不在服务端实现中")
    guide = (ROOT / "ops/acceptance/README.md").read_text(encoding="utf-8")
    listed = set(re.findall(r"^\| `([a-z_0-9]+\.(?:py|cpp|sh))", guide, re.M))
    for name in sorted(listed):
        if not (ROOT / "ops/acceptance" / name).exists():
            problems.append(f"ops/acceptance/README.md: 入口 {name} 不存在")
    standard = re.findall(r"ops/acceptance/([a-z_0-9]+\.(?:py|cpp))", (ROOT / "ops/acceptance/linux.sh").read_text(encoding="utf-8"))
    for name in sorted(set(standard) - listed - {"build_probe.py"}):
        problems.append(f"ops/acceptance/README.md: linux.sh 运行的 {name} 未列入入口表")
    return problems


def lint():
    problems = documented()
    for path in files():
        text = (ROOT / path).read_text(encoding="utf-8")
        code, comments = code_and_comments(text)
        for line in comments:
            problems.append(f"{path}:{line}: 第一方代码不写注释")
        for word in ("throw", "try", "catch"):
            count = len(re.findall(rf"\b{word}\b", code))
            if count > EXCEPTION_ALLOWED.get((path, word), 0):
                problems.append(f"{path}: 第一方代码不使用 {word}")
        if path.endswith((".hpp", ".h")):
            guard = "CHAT_" + re.sub(r"[^A-Za-z0-9]", "_", path).upper()
            if not re.match(rf"#ifndef {guard}\n#define {guard}\n", text) or not text.rstrip().endswith("#endif"):
                problems.append(f"{path}: 头文件以 #ifndef/#define {guard} 开头并以 #endif 结尾")
            if re.search(r"\busing\s+namespace\b", code):
                problems.append(f"{path}: 头文件中不使用 using namespace")
    return problems


if __name__ == "__main__":
    found = lint()
    print("\n".join(found))
    sys.exit(1 if found else 0)
