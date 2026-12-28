#include "ui_scale.hpp"

#include <QByteArray>
#include <QGuiApplication>
#include <QSettings>
#include <QtGlobal>

#include <algorithm>

namespace
{
QString settings_key() { return QStringLiteral("appearance/ui_scale_percent"); }

bool is_supported(int percent) { return std::ranges::find(ui_scale::kChoices, percent) != ui_scale::kChoices.end(); }
}

namespace ui_scale
{
QString label(int percent) { return percent == kAutomatic ? QStringLiteral("自动") : QStringLiteral("%1%").arg(percent); }

int saved_percent()
{
    const int percent = QSettings().value(settings_key(), kAutomatic).toInt();
    return is_supported(percent) ? percent : kAutomatic;
}

void save_percent(int percent)
{
    if (is_supported(percent))
    {
        QSettings().setValue(settings_key(), percent);
    }
}

void apply_saved_before_application()
{
    if (qEnvironmentVariableIsSet("QT_SCALE_FACTOR"))
    {
        return;
    }
    const int percent = saved_percent();
    if (percent == kAutomatic)
    {
        qputenv("QT_USE_PHYSICAL_DPI", "1");
        QGuiApplication::setHighDpiScaleFactorRoundingPolicy(Qt::HighDpiScaleFactorRoundingPolicy::PassThrough);
        return;
    }
    qputenv("QT_SCALE_FACTOR", QByteArray::number(percent / 100.0, 'f', 2));
}
}
