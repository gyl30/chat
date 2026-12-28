import subprocess
from ui_selection import drag_copy


def link_bounds(win):
    width = 700
    rgb = subprocess.check_output([
        "import", "-window", win, "-crop", f"{width}x180+350+284", "-depth", "8", "rgb:-"
    ], timeout=6)
    groups = []
    for y in range(180):
        blue = []
        for x in range(width):
            p = 3 * (y * width + x)
            r, g, b = rgb[p:p + 3]
            if b > 190 and b > r + 70 and b > g + 35:
                blue.append(x + 350)
        if not blue:
            continue
        if not groups or groups[-1][3] < y - 2:
            groups.append([min(blue), max(blue), y, y])
        group = groups[-1]
        group[0], group[1], group[3] = min(group[0], min(blue)), max(group[1], max(blue)), y
    return [(left, right + 1, 284 + (top + bottom) // 2) for left, right, top, bottom in groups if right - left > 48]


async def check_mixed_width(win, xdo, capture, body):
    bounds = link_bounds(win)
    assert len(bounds) == 3, f"未找到三行链接 {bounds!r}"
    (_, _, title_y), (left, right, y), (left2, right2, wrapped_y) = bounds
    assert wrapped_y - y > (y - title_y) / 3, "宽字符没有触发自动换行"
    forward = await drag_copy(win, xdo, capture, body, left, right, y)
    assert forward == "目标选取位置", f"窄字符后命中错误 {forward!r}"
    reverse = await drag_copy(win, xdo, capture, body, right2, left2, wrapped_y)
    assert reverse == "第二行目标", f"换行后反选命中错误 {reverse!r}"
    print("PASS slint 混合字宽和自动折行后的双向精确复制")
