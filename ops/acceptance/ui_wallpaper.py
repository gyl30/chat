import json
from pathlib import Path


def check_wallpaper(rgb, width):
    metrics = Path(__file__).resolve().parents[2] / "qt" / "themes" / "metrics.json"
    period = round(1.25 * json.loads(metrics.read_text(encoding="utf-8"))["chat"]["pattern_tile"])
    green = rgb[1::3]

    def edges(x, y):
        return [green[i + 2] - green[i]
                for row in range(y, y + 196)
                for i in range(row * width + x, row * width + x + 196)]

    x, y = 798, 350
    sample = edges(x, y)
    for direction, dx, dy in (("水平", period, 0), ("垂直", 0, period)):
        repeat = edges(x + dx, y + dy)
        energy = sum(a * a for a in sample) * sum(b * b for b in repeat)
        assert energy > 0, f"背景{direction}区域缺少线条"
        similarity = sum(a * b for a, b in zip(sample, repeat)) / energy ** 0.5
        assert similarity > 0.8, f"背景{direction}周期应为 {period} 像素，线条相似度仅为 {similarity:.2f}"
