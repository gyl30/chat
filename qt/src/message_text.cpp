#include "message_text.hpp"

#include <algorithm>

#include <QCache>
#include <QCryptographicHash>
#include <QDataStream>
#include <QRegularExpression>
#include <QTextOption>
#include <QtMath>

#include "emoji_text.hpp"
#include "message_links.hpp"
#include "message_markdown.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{

constexpr qsizetype kCacheCost = 16 * 1024;

QByteArray cache_key(message_text_source const& source, QFont const& font, int width)
{
    QCryptographicHash hash(QCryptographicHash::Sha256);
    QByteArray fields;
    QDataStream stream(&fields, QIODevice::WriteOnly);
    stream << source.text << source.body << source.markdown << source.card << source.links << font.key() << width
           << static_cast<qint64>(source.mentions.size());
    for (auto const& mention : source.mentions)
    {
        stream << mention.user << mention.username;
    }
    hash.addData(fields);
    return hash.result();
}

QCache<QByteArray, std::shared_ptr<message_text>>& shaped_cache()
{
    static auto* cache = []
    {
        auto* result = new QCache<QByteArray, std::shared_ptr<message_text>>(kCacheCost);
        QObject::connect(&theme_manager::instance(), &theme_manager::changed, [result] { result->clear(); });
        return result;
    }();
    return *cache;
}

std::shared_ptr<message_text> build(message_text_source const& source, QFont const& font, int width)
{
    auto result = std::make_shared<message_text>();
    auto text = source.text;
    if (source.card)
    {
        text.clear();
    }
    else if (source.markdown)
    {
        result->markdown = std::make_unique<message_markdown>(source.body, font, width, source.mentions);
        text.chop(source.body.size());
    }
    text.replace(QLatin1Char('\n'), QChar::LineSeparator);
    result->plain.setText(text);
    result->plain.setFont(font);
    QTextOption text_option;
    text_option.setWrapMode(QTextOption::WrapAtWordBoundaryOrAnywhere);
    result->plain.setTextOption(text_option);
    auto formats = emoji_formats(text, font);
    if (source.links && !result->markdown)
    {
        for (auto range : message_links(source.body))
        {
            range.start += static_cast<int>(text.size() - source.body.size());
            formats.push_back(range);
        }
    }
    if (!result->markdown && !source.mentions.isEmpty())
    {
        auto const body_start = source.text.size() - source.body.size();
        for (auto const& mention : source.mentions)
        {
            QRegularExpression pattern(
                QStringLiteral("(?<![\\p{L}\\p{N}_@])@%1(?![\\p{L}\\p{N}_@])").arg(QRegularExpression::escape(mention.username)));
            auto matches = pattern.globalMatch(source.text, body_start);
            while (matches.hasNext())
            {
                auto const match = matches.next();
                QTextCharFormat format;
                format.setForeground(themed("link"));
                formats.push_back({static_cast<int>(match.capturedStart()), static_cast<int>(match.capturedLength()), format});
            }
        }
    }
    result->plain.setFormats(formats);
    result->plain.beginLayout();
    while (true)
    {
        auto line = result->plain.createLine();
        if (!line.isValid())
        {
            break;
        }
        line.setLineWidth(width);
        line.setPosition(QPointF(0, result->height));
        result->height += qCeil(line.height());
        result->width = std::max(result->width, qCeil(line.naturalTextWidth()));
    }
    result->plain.endLayout();
    if (result->markdown)
    {
        result->prefix_height = text.isEmpty() ? 0 : result->height;
        result->width = std::max(result->width, qCeil(result->markdown->size().width()));
        result->height = result->prefix_height + qCeil(result->markdown->size().height());
    }
    return result;
}

}

message_text::message_text() = default;

message_text::~message_text() = default;

std::shared_ptr<message_text> shape_message_text(message_text_source const& source, QFont const& font, int width)
{
    auto key = cache_key(source, font, width);
    auto& cache = shaped_cache();
    if (auto const* cached = cache.object(key))
    {
        return *cached;
    }
    auto shaped = build(source, font, width);
    auto const cost = 1 + (source.text.size() + source.body.size()) / 64;
    cache.insert(std::move(key), new std::shared_ptr<message_text>(shaped), cost);
    return shaped;
}
