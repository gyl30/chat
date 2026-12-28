#include "tool_tips.hpp"

QString shortcut_tool_tip(QString const& text, QKeySequence const& shortcut)
{
    return QStringLiteral("%1 (%2)").arg(text, shortcut.toString(QKeySequence::NativeText));
}
