#ifndef CHAT_QT_SRC_UI_SCALE_HPP
#define CHAT_QT_SRC_UI_SCALE_HPP

#include <QString>

#include <array>

namespace ui_scale
{
inline constexpr int kAutomatic = 0;
inline constexpr std::array<int, 6> kChoices = {kAutomatic, 100, 125, 150, 175, 200};

int saved_percent();
void save_percent(int percent);
QString label(int percent);
void apply_saved_before_application();
}

#endif
