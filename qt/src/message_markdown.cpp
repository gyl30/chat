#include "message_markdown.hpp"
#include "message_links.hpp"
#include "theme_manager.hpp"

#include <QAbstractTextDocumentLayout>
#include <QImage>
#include <QPainter>
#include <QRegularExpression>
#include <QSet>
#include <QTextBlock>
#include <QTextCursor>
#include <QTextFrame>
#include <QUrl>

namespace
{
int quote_depth(QTextFormat const& format) { return qMin(6, format.intProperty(QTextFormat::BlockQuoteLevel)); }
}

QVariant message_markdown::loadResource(int, QUrl const&) { return QImage{}; }

message_markdown::message_markdown(QString const& source, QFont const& font, int width, QList<mention_data> const& mentions)
{
    setUndoRedoEnabled(false);
    setLayoutEnabled(false);
    setDefaultFont(font);
    setDocumentMargin(0);
    setIndentWidth(22);
    QSet<QString> actions;
    if (source.contains(QStringLiteral("](chat-action:/")))
    {
        for (auto const& line : QStringView(source).split(u'\n'))
        {
            if (line.startsWith(u'[') && line.contains(u"](chat-action:/"))
            {
                actions.insert(line.trimmed().toString());
            }
        }
    }
    setMarkdown(source, MarkdownFeatures(MarkdownDialectGitHub) | MarkdownNoHTML);
    for (auto block = lastBlock(); block.isValid(); block = block.previous())
    {
        QTextCursor cursor(block);
        auto format = block.blockFormat();
        bool const fenced = format.hasProperty(QTextFormat::BlockCodeLanguage);
        int const depth = quote_depth(format);
        if (depth)
        {
            format.setLeftMargin(fenced ? 0 : chat_theme::metrics().message.quote_indent * depth);
            format.setRightMargin(0);
        }
        if (fenced)
        {
            format.setNonBreakableLines(false);
        }
        else if (format.headingLevel())
        {
            format.setTopMargin(block == begin() ? 0 : 8);
            format.setBottomMargin(4);
        }
        else
        {
            format.setTopMargin(block == begin() ? 0 : block.textList() ? 1 : 4);
            format.setBottomMargin(block.textList() ? 1 : 3);
        }
        cursor.setBlockFormat(format);
        QList<QTextFragment> fragments;
        for (auto it = block.begin(); !it.atEnd(); ++it)
        {
            fragments.push_back(it.fragment());
        }
        for (auto it = fragments.crbegin(); it != fragments.crend(); ++it)
        {
            auto cf = it->charFormat();
            auto const pos = it->position();
            cursor.setPosition(pos);
            cursor.setPosition(pos + it->length(), QTextCursor::KeepAnchor);
            if (depth && !fenced && !cf.isAnchor())
            {
                cf.setForeground(themed("text_secondary"));
                cursor.setCharFormat(cf);
            }
            if (!fenced && cf.fontFixedPitch())
            {
                cf.setBackground(themed("subtle"));
                cf.setForeground(themed("text"));
                cursor.setCharFormat(cf);
            }
            if (cf.isImageFormat())
            {
                cursor.insertText(cf.stringProperty(QTextFormat::ImageAltText), QTextCharFormat{});
                if (cursor.hasSelection())
                {
                    cursor.removeSelectedText();
                }
            }
            else if (cf.isAnchor())
            {
                if (!actions.isEmpty() && !task_command(cf.anchorHref()).isEmpty() &&
                    actions.contains(u'[' + it->text() + QStringLiteral("](") + cf.anchorHref() + u')'))
                {
                    cf.setBackground(themed("subtle"));
                    cf.setForeground(themed("link"));
                    cf.setFontWeight(QFont::Bold);
                    cf.setFontUnderline(true);
                    cursor.setCharFormat(cf);
                    continue;
                }
                auto url = http_message_url(cf.anchorHref());
                cf.setAnchor(!url.isEmpty());
                cf.setAnchorHref(url.toString(QUrl::FullyEncoded));
                cf.setFontUnderline(!url.isEmpty());
                cf.setForeground(url.isEmpty() ? themed("text") : themed("link"));
                cursor.setCharFormat(cf);
            }
            else if (!fenced && !cf.fontFixedPitch())
            {
                for (auto const& range : message_links(it->text()))
                {
                    cursor.setPosition(pos + range.start);
                    cursor.setPosition(pos + range.start + range.length, QTextCursor::KeepAnchor);
                    cursor.mergeCharFormat(range.format);
                }
            }
        }
        for (auto const& mention : mentions)
        {
            QRegularExpression pattern(
                QStringLiteral("(?<![\\p{L}\\p{N}_@])@%1(?![\\p{L}\\p{N}_@])").arg(QRegularExpression::escape(mention.username)));
            auto matches = pattern.globalMatch(block.text());
            while (matches.hasNext())
            {
                auto m = matches.next();
                cursor.setPosition(block.position() + m.capturedStart());
                cursor.setPosition(block.position() + m.capturedEnd(), QTextCursor::KeepAnchor);
                QTextCharFormat highlight;
                highlight.setForeground(themed("link"));
                cursor.mergeCharFormat(highlight);
            }
        }
    }
    format_code_blocks(source);
    setTextWidth(width);
    setLayoutEnabled(true);
    setTextWidth(qBound(1., idealWidth(), qreal(width)));
}

namespace
{
constexpr int kCodeBlock = QTextFormat::UserProperty + 1;

bool is_code(QTextBlock const& block) { return block.isValid() && block.blockFormat().hasProperty(QTextFormat::BlockCodeLanguage); }

void decorate_code_block(QTextBlock const& block, QTextBlock const& last, QString const& language)
{
    QTextCursor cursor(block);
    cursor.setPosition(last.position() + last.length() - 1, QTextCursor::KeepAnchor);
    QTextFrameFormat frame_format;
    frame_format.setBackground(themed("subtle"));
    frame_format.setPadding(7);
    int const depth = quote_depth(block.blockFormat());
    frame_format.setLeftMargin(depth * chat_theme::metrics().message.quote_indent);
    frame_format.setProperty(QTextFormat::BlockQuoteLevel, depth);
    frame_format.setTopMargin(4);
    frame_format.setBottomMargin(4);
    frame_format.setProperty(kCodeBlock, true);
    auto* frame = cursor.insertFrame(frame_format);

    cursor = frame->firstCursorPosition();
    auto const body_format = cursor.blockFormat();
    cursor.insertBlock(body_format);
    cursor = frame->firstCursorPosition();
    QTextBlockFormat header;
    header.setAlignment(Qt::AlignRight);
    header.setBottomMargin(4);
    cursor.setBlockFormat(header);
    QTextCharFormat label;
    label.setForeground(themed("text_secondary"));
    if (!language.isEmpty())
    {
        cursor.insertText(language + QStringLiteral("   "), label);
    }
    label.setAnchor(true);
    label.setAnchorHref(QStringLiteral("chat-copy:%1").arg(frame->objectIndex()));
    label.setFontUnderline(true);
    label.setForeground(themed("link"));
    cursor.insertText(QStringLiteral("复制代码"), label);
    for (auto separator : {frame->firstCursorPosition().block().previous(), frame->lastCursorPosition().block().next()})
    {
        if (separator.isValid() && separator.length() == 1)
        {
            QTextBlockFormat gap;
            gap.setLineHeight(1, QTextBlockFormat::FixedHeight);
            QTextCursor(separator).setBlockFormat(gap);
        }
    }
}
}

void message_markdown::format_code_blocks(QString const& source)
{
    static QRegularExpression const fence(QStringLiteral(R"(^[ \t>]*(?:(?:[-+*]|\d+[.)])\s+)?(\x60{3,}|~{3,})(.*)$)"));
    auto const lines = QStringView(source).split(u'\n');
    auto block = begin();
    for (qsizetype i = 0; i < lines.size(); ++i)
    {
        while (block.isValid() && !block.blockFormat().hasProperty(QTextFormat::BlockCodeFence))
        {
            block = block.next();
        }
        if (!block.isValid())
        {
            break;
        }
        auto const open = fence.matchView(lines[i]);
        auto const marker = open.capturedView(1);
        auto const language = block.blockFormat().stringProperty(QTextFormat::BlockCodeLanguage);
        if (!open.hasMatch() || !marker.startsWith(block.blockFormat().stringProperty(QTextFormat::BlockCodeFence)) ||
            open.captured(2).simplified().section(u' ', 0, 0) != language)
        {
            continue;
        }
        auto const prefix = lines[i].first(open.capturedStart(1));
        bool const in_list = block.textList() || block.blockFormat().indent() > 0;
        auto next = block;
        qsizetype end = i + 1;
        for (; end < lines.size(); ++end)
        {
            auto line = lines[end];
            if (line.endsWith(u'\r'))
            {
                line.chop(1);
            }
            auto const close = fence.matchView(line);
            if (close.hasMatch() && close.capturedView(1).startsWith(marker) && close.capturedView(2).trimmed().isEmpty())
            {
                auto const preceding = line.first(close.capturedStart(1));
                auto const indent = preceding.sliced(preceding.lastIndexOf(u'>') + 1);
                auto const base = in_list ? prefix.size() - prefix.lastIndexOf(u'>') - 1 : qsizetype(preceding.contains(u'>'));
                if (preceding.count(u'>') == prefix.count(u'>') && indent.trimmed().isEmpty() && indent.size() <= base + 3)
                {
                    break;
                }
            }
            if (!is_code(next) || next.blockFormat().stringProperty(QTextFormat::BlockCodeLanguage) != language)
            {
                break;
            }
            auto const text = next.text();
            if (!line.endsWith(text) && !(line.contains(u'\t') && line.endsWith(QStringView(text).trimmed())))
            {
                break;
            }
            next = next.next();
        }
        if (next == block)
        {
            continue;
        }
        decorate_code_block(block, next.isValid() ? next.previous() : lastBlock(), language);
        block = next;
        i = end - 1;
    }
    for (auto first = begin(); first.isValid();)
    {
        auto is_indented = [](QTextBlock const& b) { return is_code(b) && !b.blockFormat().hasProperty(QTextFormat::BlockCodeFence); };
        if (!is_indented(first))
        {
            first = first.next();
            continue;
        }
        auto last = first;
        while (is_indented(last.next()))
        {
            last = last.next();
        }
        auto next = last.next();
        decorate_code_block(first, last, {});
        first = next;
    }
}

namespace
{
message_code frame_code(QTextFrame const* frame)
{
    if (!frame || !frame->frameFormat().boolProperty(kCodeBlock))
    {
        return {};
    }
    QStringList lines;
    for (auto block = frame->firstCursorPosition().block().next(); block.isValid() && block.position() <= frame->lastPosition(); block = block.next())
    {
        lines.append(block.text());
    }
    return {frame->objectIndex(), lines.join(u'\n')};
}
}

message_code message_markdown::code_at(QPointF point) const
{
    int const pos = documentLayout()->hitTest(point, Qt::ExactHit);
    return pos < 0 ? message_code{} : frame_code(frameAt(pos));
}

message_code message_markdown::code_for_link(QUrl const& url) const
{
    return url.scheme() == QStringLiteral("chat-copy") ? frame_code(qobject_cast<QTextFrame*>(object(url.path().toInt()))) : message_code{};
}

void message_markdown::draw_copied(QPainter& painter, int id) const
{
    auto* frame = qobject_cast<QTextFrame*>(object(id));
    if (!frame || !frame->frameFormat().boolProperty(kCodeBlock))
    {
        return;
    }
    const auto header = frame->firstCursorPosition().block();
    const auto origin = documentLayout()->blockBoundingRect(header).topLeft();
    for (auto it = header.begin(); !it.atEnd(); ++it)
    {
        const auto label = it.fragment();
        if (!label.charFormat().isAnchor())
        {
            continue;
        }
        const int start = label.position() - header.position();
        const auto line = header.layout()->lineForTextPosition(start);
        if (!line.isValid())
        {
            return;
        }
        const auto x = line.cursorToX(start);
        const auto right = line.cursorToX(start + label.length());
        const QRectF rect(origin + QPointF(x, line.y()), QSizeF(right - x, line.height()));
        painter.save();
        painter.fillRect(rect, frame->frameFormat().background());
        painter.setFont(defaultFont());
        painter.setPen(themed("online"));
        painter.drawText(rect, Qt::AlignCenter | Qt::TextSingleLine, QStringLiteral("已复制"));
        painter.restore();
        return;
    }
}

void message_markdown::draw_quote_guides(QPainter& painter) const
{
    int previous_depth = 0;
    qreal previous_bottom = 0;
    for (auto it = rootFrame()->begin(); !it.atEnd(); ++it)
    {
        auto* frame = it.currentFrame();
        auto block = it.currentBlock();
        int const depth = frame ? quote_depth(frame->frameFormat()) : quote_depth(block.blockFormat());
        if (!depth)
        {
            if (frame || (block.isValid() && block.length() > 1))
            {
                previous_depth = 0;
            }
            continue;
        }
        QRectF rect = frame ? documentLayout()->frameBoundingRect(frame) : documentLayout()->blockBoundingRect(block);
        for (int level = 0; level < depth; ++level)
        {
            qreal top = level < previous_depth ? qMin(previous_bottom, rect.top()) : rect.top();
            painter.fillRect(QRectF(documentMargin() + level * chat_theme::metrics().message.quote_indent + 2, top, 2, rect.bottom() - top),
                             themed("border_strong"));
        }
        previous_depth = depth;
        previous_bottom = rect.bottom();
    }
}
