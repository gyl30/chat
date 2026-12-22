#ifndef CHAT_QT_SRC_MOTION_HPP
#define CHAT_QT_SRC_MOTION_HPP

namespace motion
{
inline constexpr int kFastMs = 120;
inline constexpr int kStandardMs = 180;
inline constexpr int kSlowMs = 280;

bool reduce_saved();
void save_reduce(bool reduce);
bool reduced();
int duration(int milliseconds);
}

#endif
