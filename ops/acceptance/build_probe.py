import json
from pathlib import Path
import shlex
import subprocess
import sys

build, target = (Path(x).resolve() for x in sys.argv[1:3])
source = (
    Path(sys.argv[3]).resolve()
    if len(sys.argv) > 3
    else Path(__file__).with_name("qt_probe.cpp").resolve()
)
program = sys.argv[4] if len(sys.argv) > 4 else "client"
folder = build / "qt" if program == "client" else build
target.parent.mkdir(parents=True, exist_ok=True)
unit = next(
    u
    for u in json.loads((build / "compile_commands.json").read_text())
    if f"/{program}.dir/src/main.cpp.o " in u["command"]
)
args = shlex.split(unit["command"])
obj = target.with_suffix(".o")
args[args.index("-o") + 1] = str(obj)
args[args.index(unit["file"])] = str(source)
subprocess.run(
    args + ["-UNDEBUG", "-fno-access-control", "-I" + str(Path(unit["file"]).parent)],
    cwd=unit["directory"],
    check=True,
)
if (build / "build.ninja").exists():
    line = subprocess.check_output(
        ["ninja", "-t", "commands", program], cwd=build, text=True
    ).splitlines()[-1]
    args = shlex.split(line.split("&&")[1])
    cwd = build
else:
    cwd = folder
    args = shlex.split((cwd / f"CMakeFiles/{program}.dir/link.txt").read_text())
args[args.index("-o") + 1] = str(target)
(old,) = (a for a in args if a.endswith("/main.cpp.o"))
args[args.index(old)] = str(obj)
subprocess.run(args, cwd=cwd, check=True)
themes = target.parent / "themes"
if program == "client" and not themes.exists():
    themes.symlink_to(build / "qt/themes", target_is_directory=True)
