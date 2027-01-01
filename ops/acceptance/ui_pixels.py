import argparse
import json
from pathlib import Path

from PIL import Image, ImageChops


def region(value):
    try:
        name, coordinates = value.split("=", 1)
        x, y, width, height = map(int, coordinates.split(","))
        if not name or name == "window" or min(x, y) < 0 or min(width, height) <= 0:
            raise ValueError
    except ValueError:
        raise argparse.ArgumentTypeError("区域格式为 名称=x,y,宽,高") from None
    return name, (x, y, x + width, y + height)


def statistics(delta, box):
    x, y, right, bottom = box
    if right > delta.width or bottom > delta.height:
        raise ValueError(f"区域 {box} 超出截图 {delta.size}")
    part = delta.crop(box)
    bounds = part.getbbox()
    histogram = part.histogram()
    return dict(
        pixels=part.width * part.height,
        changed=part.width * part.height - histogram[0],
        max_error=part.getextrema()[1],
        bounds=[bounds[0] + x, bounds[1] + y, bounds[2] + x, bounds[3] + y] if bounds else None,
    )


def compare(qt, iced, regions):
    with Image.open(qt) as left, Image.open(iced) as right:
        if left.size != right.size:
            raise ValueError(f"截图尺寸不同 {left.size} 和 {right.size}")
        difference = ImageChops.difference(left.convert("RGB"), right.convert("RGB"))
    red, green, blue = difference.split()
    delta = ImageChops.lighter(red, ImageChops.lighter(green, blue))
    boxes = {"window": (0, 0, delta.width, delta.height), **regions}
    return {name: statistics(delta, box) for name, box in boxes.items()}


def check(directory, scenes, regions):
    if not scenes:
        scenes = sorted({path.name.rsplit(".", 2)[0] for client in ("qt", "iced")
                         for path in directory.glob(f"*.{client}.png")})
    if not scenes:
        raise ValueError(f"{directory} 没有成对截图")
    passed = True
    for scene in scenes:
        try:
            result = compare(directory / f"{scene}.qt.png", directory / f"{scene}.iced.png", regions)
        except (OSError, ValueError) as error:
            raise ValueError(f"{directory}/{scene} {error}") from error
        print(json.dumps(dict(directory=str(directory), scene=scene, regions=result), ensure_ascii=False))
        passed &= result["window"]["changed"] == 0
    return passed


def main():
    parser = argparse.ArgumentParser(description="用 Pillow 严格比较同目录的 场景.qt.png 和 场景.iced.png，逐场景输出 JSON 行")
    parser.add_argument("directories", type=Path, nargs="+")
    parser.add_argument("--scene", action="append", help="每个目录必须存在的场景，可重复指定，默认检查两端所有场景")
    parser.add_argument("--region", type=region, action="append", default=[], help="额外统计 名称=x,y,宽,高，仍按全图决定是否通过")
    args = parser.parse_args()
    regions = dict(args.region)
    if len(regions) != len(args.region):
        parser.error("区域名称重复")
    passed = True
    for directory in args.directories:
        try:
            passed &= check(directory, args.scene, regions)
        except ValueError as error:
            parser.error(str(error))
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
