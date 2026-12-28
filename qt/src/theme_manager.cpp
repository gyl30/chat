#include "theme_manager.hpp"

#include "theme.hpp"
#include "theme_metrics.hpp"

#include <tuple>
#include <utility>

#include <QApplication>
#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QRegularExpression>
#include <QSettings>
#include <QStandardPaths>
#include <QStyleHints>
#include <QWidget>

namespace
{
QtMessageHandler style_warning_fallback = nullptr;
bool style_sheet_rejected = false;

void watch_style_warnings(QtMsgType type, QMessageLogContext const& context, QString const& message)
{
    if (message.startsWith(QStringLiteral("Could not parse stylesheet")))
    {
        style_sheet_rejected = true;
        return;
    }
    if (style_warning_fallback)
    {
        style_warning_fallback(type, context, message);
    }
}

struct theme_data
{
    theme_metrics metrics;
    QHash<QString, QColor> colors;
    QHash<QString, qreal> opacities;
    QList<QColor> avatars;
    QString sheet;
    std::unique_ptr<QTemporaryDir> icons;
};

constexpr char const* kRequiredRoles[]{"canvas",
                                       "canvas_hover",
                                       "panel",
                                       "surface",
                                       "subtle",
                                       "selected",
                                       "bubble_in",
                                       "bubble_out",
                                       "reaction_own",
                                       "border",
                                       "border_strong",
                                       "focus",
                                       "text",
                                       "text_secondary",
                                       "text_muted",
                                       "accent",
                                       "accent_hover",
                                       "accent_pressed",
                                       "accent_disabled",
                                       "online",
                                       "link",
                                       "danger",
                                       "danger_hover",
                                       "danger_soft",
                                       "on_accent",
                                       "avatar_text",
                                       "highlight",
                                       "badge_text",
                                       "message_sender",
                                       "reaction_text",
                                       "day_pill",
                                       "message_focus",
                                       "message_muted",
                                       "read",
                                       "input_border",
                                       "input_hover",
                                       "chat_title_bar",
                                       "chat_sidebar",
                                       "shadow",
                                       "media_overlay",
                                       "media_overlay_text",
                                       "tile_glyph",
                                       "tile_blue",
                                       "tile_orange",
                                       "tile_green",
                                       "background_jade_start",
                                       "background_jade_end",
                                       "background_sky_start",
                                       "background_sky_end",
                                       "background_sand_start",
                                       "background_sand_end",
                                       "background_night_start",
                                       "background_night_end",
                                       "check_mark",
                                       "title_bar_icon",
                                       "popup_title_icon",
                                       "toolbar_icon",
                                       "navigation_icon",
                                       "avatar_frame"};

constexpr char const* kRequiredOpacities[]{"scrim", "background_pattern", "popup_shadow", "window_shadow", "media_overlay", "message_hover"};

struct appearance_entry
{
    chat_appearance value;
    char const* setting;
    char const* theme;
};

constexpr appearance_entry kAppearances[]{{chat_appearance::kSystem, "system", ""},
                                          {chat_appearance::kLight, "light", "daylight"},
                                          {chat_appearance::kDark, "dark", "midnight"},
                                          {chat_appearance::kXp, "xp", "xp"},
                                          {chat_appearance::kPlatinum, "platinum", "platinum"},
                                          {chat_appearance::kAqua, "aqua", "aqua"}};

appearance_entry const& appearance_entry_of(chat_appearance value)
{
    for (auto const& entry : kAppearances)
    {
        if (entry.value == value)
        {
            return entry;
        }
    }
    return kAppearances[0];
}

QString appearance_key(chat_appearance value) { return QString::fromLatin1(appearance_entry_of(value).setting); }

chat_appearance appearance_from_key(QString const& key)
{
    for (auto const& entry : kAppearances)
    {
        if (key == QLatin1StringView(entry.setting))
        {
            return entry.value;
        }
    }
    return chat_appearance::kSystem;
}

QString theme_key(chat_appearance value, bool system_dark)
{
    if (value == chat_appearance::kSystem)
    {
        value = system_dark ? chat_appearance::kDark : chat_appearance::kLight;
    }
    return QString::fromLatin1(appearance_entry_of(value).theme);
}

QString packaged_directory() { return QDir(QCoreApplication::applicationDirPath()).filePath(QStringLiteral("themes")); }

bool read_file(QString const& path, QByteArray& contents, QString& error)
{
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly))
    {
        error = QStringLiteral("无法读取主题文件 %1：%2").arg(path, file.errorString());
        return false;
    }
    contents = file.readAll();
    if (file.error() != QFileDevice::NoError)
    {
        error = QStringLiteral("读取主题文件失败 %1：%2").arg(path, file.errorString());
        return false;
    }
    return true;
}

bool expand(QString& text, QHash<QString, QColor> const& colors, QString& error)
{
    QRegularExpression const token(QStringLiteral(R"(\$\{([a-z_]+)(\.rgb)?\})"));
    auto matches = token.globalMatch(text);
    while (matches.hasNext())
    {
        auto const match = matches.next();
        auto const it = colors.constFind(match.captured(1));
        if (it == colors.cend())
        {
            error = QStringLiteral("主题样式引用了未知颜色：%1").arg(match.captured(1));
            return false;
        }
    }
    for (auto it = colors.cbegin(); it != colors.cend(); ++it)
    {
        text.replace(QStringLiteral("${%1.rgb}").arg(it.key()), QStringLiteral("%1, %2, %3").arg(it->red()).arg(it->green()).arg(it->blue()));
        text.replace(QStringLiteral("${%1}").arg(it.key()), it->name(QColor::HexRgb));
    }
    if (text.contains(QStringLiteral("${")))
    {
        error = QStringLiteral("主题样式包含无效的颜色占位符");
        return false;
    }
    return true;
}

bool load(QString const& key, bool overrides, theme_data& data, QString& error)
{
    QDir packaged(packaged_directory());
    QDir user(QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation) + QStringLiteral("/themes"));
    auto path = [&](QString const& name)
    {
        auto const candidate = user.filePath(name);
        return overrides && QFile::exists(candidate) ? candidate : packaged.filePath(name);
    };
    QByteArray json, common, sheet, sizes;
    if (!read_file(path(key + QStringLiteral(".json")), json, error) || !read_file(packaged.filePath(QStringLiteral("common.qss")), common, error) ||
        !read_file(path(key + QStringLiteral(".qss")), sheet, error) || !read_file(path(QStringLiteral("metrics.json")), sizes, error))
    {
        return false;
    }
    if (!parse_metrics(sizes, data.metrics, error))
    {
        error += QStringLiteral("：%1").arg(path(QStringLiteral("metrics.json")));
        return false;
    }
    QJsonParseError parse_error;
    auto const document = QJsonDocument::fromJson(json, &parse_error);
    if (parse_error.error != QJsonParseError::NoError || !document.isObject())
    {
        error = QStringLiteral("主题 JSON 无效：%1（%2）").arg(path(key + QStringLiteral(".json")), parse_error.errorString());
        return false;
    }
    auto const object = document.object();
    if (!override_metrics(object.value(QStringLiteral("metrics")).toObject(), data.metrics, error))
    {
        error += QStringLiteral("：%1").arg(path(key + QStringLiteral(".json")));
        return false;
    }
    auto const colors = object.value(QStringLiteral("colors")).toObject();
    auto valid_color = [](QJsonValue const& value)
    {
        static QRegularExpression const hex(QStringLiteral("^#[0-9A-Fa-f]{6}$"));
        return value.isString() && hex.match(value.toString()).hasMatch();
    };
    for (auto it = colors.constBegin(); it != colors.constEnd(); ++it)
    {
        if (valid_color(it.value()))
        {
            data.colors.insert(it.key(), QColor(it.value().toString()));
        }
    }
    for (auto const* role : kRequiredRoles)
    {
        auto const name = QString::fromLatin1(role);
        if (!data.colors.contains(name))
        {
            error = QStringLiteral("主题缺少有效的颜色 %1：%2").arg(name, path(key + QStringLiteral(".json")));
            return false;
        }
    }
    const auto scrim = QStringLiteral("scrim");
    if (!data.colors.contains(scrim))
    {
        data.colors.insert(scrim, data.colors.value(key == QStringLiteral("daylight") ? QStringLiteral("text") : QStringLiteral("on_accent")));
    }
    auto const opacities = object.value(QStringLiteral("opacity")).toObject();
    for (auto const* role : kRequiredOpacities)
    {
        auto const name = QString::fromLatin1(role);
        auto const value = opacities.value(name);
        if (!value.isDouble() || value.toDouble() < 0 || value.toDouble() > 1)
        {
            error = QStringLiteral("主题缺少有效的透明度 %1（应为 0 到 1）：%2").arg(name, path(key + QStringLiteral(".json")));
            return false;
        }
        data.opacities.insert(name, value.toDouble());
    }
    auto const avatars = object.value(QStringLiteral("avatars")).toArray();
    if (avatars.isEmpty())
    {
        error = QStringLiteral("主题缺少头像配色");
        return false;
    }
    for (auto const& value : avatars)
    {
        if (!valid_color(value))
        {
            error = QStringLiteral("主题包含无效的头像颜色");
            return false;
        }
        data.avatars.push_back(QColor(value.toString()));
    }
    data.sheet = QString::fromUtf8(common) + QLatin1Char('\n') + QString::fromUtf8(sheet);
    data.icons = std::make_unique<QTemporaryDir>();
    if (!data.icons->isValid())
    {
        error = QStringLiteral("无法创建主题图标目录");
        return false;
    }
    for (auto const& [name, role, token] : {std::tuple{"check", "check_mark", "${check_icon}"},
                                            std::tuple{"chevron-down", "text_secondary", "${chevron_icon}"},
                                            std::tuple{"chevron-up", "text_secondary", "${up_icon}"}})
    {
        QByteArray icon;
        if (!read_file(QStringLiteral(":/icons/%1.svg").arg(QString::fromLatin1(name)), icon, error))
        {
            return false;
        }
        icon.replace("currentColor", data.colors.value(QString::fromLatin1(role)).name().toUtf8());
        auto const icon_path = data.icons->filePath(QStringLiteral("%1.svg").arg(QString::fromLatin1(name)));
        QFile output(icon_path);
        if (!output.open(QIODevice::WriteOnly) || output.write(icon) != icon.size())
        {
            error = QStringLiteral("无法写入主题图标：%1").arg(icon_path);
            return false;
        }
        output.close();
        data.sheet.replace(QString::fromLatin1(token), QDir::fromNativeSeparators(icon_path));
    }
    expand_metrics(data.sheet, data.metrics);
    if (!expand(data.sheet, data.colors, error))
    {
        return false;
    }
    QWidget probe;
    probe.setObjectName(QStringLiteral("themeValidationProbe"));
    style_sheet_rejected = false;
    style_warning_fallback = qInstallMessageHandler(watch_style_warnings);
    probe.setStyleSheet(data.sheet + QStringLiteral("\nQWidget#themeValidationProbe { qproperty-windowTitle: \"chat_theme_valid\"; }"));
    probe.ensurePolished();
    qInstallMessageHandler(style_warning_fallback);
    if (style_sheet_rejected || probe.windowTitle() != QStringLiteral("chat_theme_valid"))
    {
        error = QStringLiteral("主题样式语法无效：%1（共享样式：%2）")
                    .arg(path(key + QStringLiteral(".qss")), packaged.filePath(QStringLiteral("common.qss")));
        return false;
    }
    return true;
}
}

theme_manager& theme_manager::instance()
{
    static auto* manager = new theme_manager;
    return *manager;
}

theme_manager::theme_manager() : QObject(QCoreApplication::instance())
{
    if (auto* application = qobject_cast<QApplication*>(QCoreApplication::instance()))
    {
        original_palette_ = application->palette();
    }
    auto* hints = QGuiApplication::styleHints();
    system_dark_ = hints->colorScheme() == Qt::ColorScheme::Dark;
    connect(hints,
            &QStyleHints::colorSchemeChanged,
            this,
            [this](Qt::ColorScheme scheme)
            {
                system_dark_ = scheme == Qt::ColorScheme::Dark;
                if (appearance_ == chat_appearance::kSystem)
                {
                    reload();
                }
            });
    if (QCoreApplication::organizationName().isEmpty())
    {
        appearance_ = chat_appearance::kLight;
    }
    reload();
}

void theme_manager::set_appearance(chat_appearance appearance)
{
    if (appearance_ == appearance)
    {
        return;
    }
    if (apply(appearance))
    {
        save_settings();
    }
}

void theme_manager::set_background(chat_background choice)
{
    if (background_ == choice)
    {
        return;
    }
    background_ = choice;
    QSettings settings;
    settings.setValue(QStringLiteral("appearance/chat_background"), static_cast<int>(choice));
    emit background_changed();
}

void theme_manager::load_settings()
{
    if (QCoreApplication::organizationName().isEmpty())
    {
        reload();
        return;
    }
    QSettings settings;
    const int background = settings.value(QStringLiteral("appearance/chat_background")).toInt();
    if (background >= 0 && background < static_cast<int>(chat_background::kCount))
    {
        background_ = static_cast<chat_background>(background);
    }
    auto const mode = settings.value(QStringLiteral("appearance/mode"), QStringLiteral("system")).toString();
    auto const appearance = appearance_from_key(mode);
    if (apply(appearance))
    {
        save_settings();
    }
}

void theme_manager::save_settings() const
{
    if (QCoreApplication::organizationName().isEmpty())
    {
        return;
    }
    QSettings settings;
    settings.setValue(QStringLiteral("appearance/mode"), appearance_key(appearance_));
    settings.remove(QStringLiteral("appearance/theme"));
}

bool theme_manager::reload() { return apply(appearance_); }

bool theme_manager::apply(chat_appearance appearance)
{
    auto const key = theme_key(appearance, system_dark_);
    theme_data data;
    QString error;
    bool loaded = load(key, true, data, error);
    if (!loaded)
    {
        data = {};
        QString packaged_error;
        loaded = load(key, false, data, packaged_error);
        if (!loaded)
        {
            error += QLatin1Char('\n') + packaged_error;
        }
    }
    error_ = error;
    if (!error.isEmpty())
    {
        qWarning().noquote() << error;
        emit load_failed(error);
    }
    if (!loaded)
    {
        return false;
    }
    auto previous_icons = std::move(icon_directory_);
    icon_directory_ = std::move(data.icons);
    metrics_ = std::move(data.metrics);
    colors_ = std::move(data.colors);
    opacities_ = std::move(data.opacities);
    avatars_ = std::move(data.avatars);
    sheet_ = std::move(data.sheet);
    appearance_ = appearance;
    dark_ = key == QStringLiteral("midnight");
    if (auto* application = qobject_cast<QApplication*>(QCoreApplication::instance()))
    {
        QPalette palette(original_palette_);
        auto set = [&](QPalette::ColorRole target, char const* source) { palette.setColor(target, color(QString::fromLatin1(source))); };
        set(QPalette::Window, "canvas");
        set(QPalette::WindowText, "text");
        set(QPalette::Base, "surface");
        set(QPalette::AlternateBase, "subtle");
        set(QPalette::Text, "text");
        set(QPalette::Button, "surface");
        set(QPalette::ButtonText, "text");
        set(QPalette::Highlight, "selected");
        set(QPalette::HighlightedText, "text");
        set(QPalette::ToolTipBase, "surface");
        set(QPalette::ToolTipText, "text");
        set(QPalette::PlaceholderText, "text_muted");
        set(QPalette::Link, "link");
        for (auto role : {QPalette::WindowText, QPalette::Text, QPalette::ButtonText})
        {
            palette.setColor(QPalette::Disabled, role, color(QStringLiteral("text_muted")));
        }
        application->setPalette(palette);
    }
    emit changed();
    return true;
}

QColor theme_manager::color(QString const& role) const
{
    auto const it = colors_.constFind(role);
    Q_ASSERT_X(it != colors_.cend(), "theme_manager::color", qPrintable(role));
    return it != colors_.cend() ? *it : QColor();
}

qreal theme_manager::opacity(QString const& role) const
{
    auto const it = opacities_.constFind(role);
    Q_ASSERT_X(it != opacities_.cend(), "theme_manager::opacity", qPrintable(role));
    return it != opacities_.cend() ? *it : 1.0;
}

QColor theme_manager::avatar_background(quint64 seed) const
{
    return avatars_.isEmpty() ? QColor() : avatars_.at(static_cast<qsizetype>(seed % static_cast<quint64>(avatars_.size())));
}

QColor themed(char const* role) { return theme_manager::instance().color(QString::fromLatin1(role)); }

qreal themed_opacity(char const* role) { return theme_manager::instance().opacity(QString::fromLatin1(role)); }

QColor themed(char const* role, char const* opacity)
{
    auto color = themed(role);
    color.setAlphaF(static_cast<float>(themed_opacity(opacity)));
    return color;
}
