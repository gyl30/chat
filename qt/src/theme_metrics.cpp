#include "theme_metrics.hpp"

#include <type_traits>

#include <boost/pfr.hpp>

#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>

#include "theme_manager.hpp"

namespace
{

constexpr int kMaximumMetric = 4096;
constexpr int kLightestWeight = 100;
constexpr int kBoldestWeight = 900;

bool read_integer(QJsonValue const& value, int minimum, int maximum, int& result)
{
    auto const number = value.toInt(minimum - 1);
    if (!value.isDouble() || value.toDouble() != number || number < minimum || number > maximum)
    {
        return false;
    }
    result = number;
    return true;
}

enum class metric_scope
{
    kComplete,
    kOverride
};

bool read_value(QJsonValue const& value, int& result) { return read_integer(value, 0, kMaximumMetric, result); }

bool read_value(QJsonValue const& value, bool& result)
{
    if (!value.isBool())
    {
        return false;
    }
    result = value.toBool();
    return true;
}

bool read_value(QJsonValue const& value, QFont::Weight& result)
{
    int number = 0;
    if (!read_integer(value, kLightestWeight, kBoldestWeight, number))
    {
        return false;
    }
    result = static_cast<QFont::Weight>(number);
    return true;
}

bool read_value(QJsonValue const& value, QMargins& result)
{
    auto const array = value.toArray();
    int left = 0, top = 0, right = 0, bottom = 0;
    if (!value.isArray() || array.size() != 4 || !read_value(array[0], left) || !read_value(array[1], top) || !read_value(array[2], right) ||
        !read_value(array[3], bottom))
    {
        return false;
    }
    result = {left, top, right, bottom};
    return true;
}

bool read_value(QJsonValue const& value, QString& result)
{
    if (!value.isString() || value.toString().isEmpty() || value.toString().contains(QLatin1Char('"')))
    {
        return false;
    }
    result = value.toString();
    return true;
}

bool read_value(QJsonValue const& value, QStringList& result)
{
    auto const array = value.toArray();
    if (!value.isArray() || array.isEmpty())
    {
        return false;
    }
    result.clear();
    for (auto const& item : array)
    {
        QString name;
        if (!read_value(item, name))
        {
            return false;
        }
        result.push_back(name);
    }
    return true;
}

template <class T>
QString expected_format()
{
    if constexpr (std::is_same_v<T, QMargins>)
    {
        return QStringLiteral("[左, 上, 右, 下] 四个 0 到 %1 的整数").arg(kMaximumMetric);
    }
    else if constexpr (std::is_same_v<T, QFont::Weight>)
    {
        return QStringLiteral("%1 到 %2 的整数").arg(kLightestWeight).arg(kBoldestWeight);
    }
    else if constexpr (std::is_same_v<T, QString>)
    {
        return QStringLiteral("非空字体名");
    }
    else if constexpr (std::is_same_v<T, QStringList>)
    {
        return QStringLiteral("非空字体名数组");
    }
    else if constexpr (std::is_same_v<T, bool>)
    {
        return QStringLiteral("true 或 false");
    }
    else
    {
        return QStringLiteral("0 到 %1 的整数").arg(kMaximumMetric);
    }
}

QString name_of(std::string_view name) { return QString::fromLatin1(name.data(), static_cast<qsizetype>(name.size())); }

QString unknown_key(QJsonObject const& object, QStringList const& names)
{
    for (auto const& key : object.keys())
    {
        if (!names.contains(key))
        {
            return key;
        }
    }
    return {};
}

template <class TGroup>
bool read_group(QJsonObject const& object, QString const& group, metric_scope scope, TGroup& result, QString& error)
{
    QStringList names;
    auto valid = true;
    boost::pfr::for_each_field_with_name(
        result,
        [&](std::string_view name, auto& field)
        {
            auto const key = name_of(name);
            if (!valid)
            {
                return;
            }
            names.push_back(key);
            if (scope == metric_scope::kOverride && !object.contains(key))
            {
                return;
            }
            if (!read_value(object.value(key), field))
            {
                using field_type = std::remove_cvref_t<decltype(field)>;
                error = QStringLiteral("尺寸配置缺少有效的 %1.%2（应为 %3）").arg(group, key, expected_format<field_type>());
                valid = false;
            }
        });
    if (!valid)
    {
        return false;
    }
    auto const unknown = unknown_key(object, names);
    if (!unknown.isEmpty())
    {
        error = QStringLiteral("尺寸配置包含未知项 %1.%2").arg(group, unknown);
        return false;
    }
    return true;
}

QString family_list(QStringList const& families)
{
    QStringList quoted;
    for (auto const& name : families)
    {
        quoted.push_back(QStringLiteral("\"%1\"").arg(name));
    }
    quoted.push_back(QStringLiteral("sans-serif"));
    return quoted.join(QStringLiteral(", "));
}

bool read_metrics(QJsonObject const& root, metric_scope scope, theme_metrics& metrics, QString& error)
{
    QStringList names;
    auto valid = true;
    boost::pfr::for_each_field_with_name(metrics,
                                         [&](std::string_view name, auto& group)
                                         {
                                             auto const key = name_of(name);
                                             names.push_back(key);
                                             if (scope == metric_scope::kOverride && !root.contains(key))
                                             {
                                                 return;
                                             }
                                             valid = valid && read_group(root.value(key).toObject(), key, scope, group, error);
                                         });
    if (!valid)
    {
        return false;
    }
    auto const unknown = unknown_key(root, names);
    if (!unknown.isEmpty())
    {
        error = QStringLiteral("尺寸配置包含未知分组 %1").arg(unknown);
        return false;
    }
    return true;
}

}

bool parse_metrics(QByteArray const& json, theme_metrics& metrics, QString& error)
{
    QJsonParseError parse_error;
    auto const document = QJsonDocument::fromJson(json, &parse_error);
    if (parse_error.error != QJsonParseError::NoError || !document.isObject())
    {
        error = QStringLiteral("尺寸配置 JSON 无效：%1").arg(parse_error.errorString());
        return false;
    }
    return read_metrics(document.object(), metric_scope::kComplete, metrics, error);
}

bool override_metrics(QJsonObject const& overrides, theme_metrics& metrics, QString& error)
{
    return read_metrics(overrides, metric_scope::kOverride, metrics, error);
}

void expand_metrics(QString& text, theme_metrics const& metrics)
{
    boost::pfr::for_each_field_with_name(metrics,
                                         [&](std::string_view group_name, auto const& group)
                                         {
                                             auto const group_key = name_of(group_name);
                                             boost::pfr::for_each_field_with_name(
                                                 group,
                                                 [&](std::string_view name, auto const& field)
                                                 {
                                                     using field_type = std::remove_cvref_t<decltype(field)>;
                                                     auto const token = QStringLiteral("${%1.%2}").arg(group_key, name_of(name));
                                                     if constexpr (std::is_same_v<field_type, int>)
                                                     {
                                                         text.replace(token, QStringLiteral("%1px").arg(field));
                                                     }
                                                     else if constexpr (std::is_same_v<field_type, QFont::Weight>)
                                                     {
                                                         text.replace(token, QString::number(static_cast<int>(field)));
                                                     }
                                                 });
                                         });
    text.replace(QStringLiteral("${font.family}"), family_list(metrics.font.families));
}

theme_metrics const& chat_theme::metrics() { return theme_manager::instance().metrics(); }
