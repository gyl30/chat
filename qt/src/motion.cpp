#include "motion.hpp"

#include <QAccessibilityHints>
#include <QGuiApplication>
#include <QSettings>
#include <QStyleHints>

#include <optional>

namespace
{
QString settings_key() { return QStringLiteral("appearance/reduce_motion"); }

std::optional<bool>& saved_choice()
{
    static std::optional<bool> choice;
    return choice;
}

bool system_prefers_reduced()
{
    auto const* hints = QGuiApplication::styleHints();
    return hints && hints->accessibility() && hints->accessibility()->motionPreference() == Qt::MotionPreference::ReducedMotion;
}
}

namespace motion
{
bool reduce_saved()
{
    auto& choice = saved_choice();
    if (!choice)
    {
        choice = QSettings().value(settings_key(), false).toBool();
    }
    return *choice;
}

void save_reduce(bool reduce)
{
    QSettings().setValue(settings_key(), reduce);
    saved_choice() = reduce;
}

bool reduced() { return reduce_saved() || system_prefers_reduced(); }

int duration(int milliseconds) { return reduced() ? 0 : milliseconds; }
}
