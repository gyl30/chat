#include "chat_widget.hpp"
#include "emoji_segments.hpp"
#include "emoji_text.hpp"
#include "message_delegate.hpp"
#include "message_links.hpp"
#include "message_markdown.hpp"
#include "theme_manager.hpp"
#include <QApplication>
#include <QElapsedTimer>
#include <QImage>
#include <QListView>
#include <QPainter>
#include <chrono>
#include <cstdlib>
#include <iostream>
#include <random>

namespace
{

constexpr qint64 kRepaintBudgetMs = 250;

QStringList const kAtoms = {
    "a",
    "中",
    "😀",
    "👩‍💻",
    "🇨🇳",
    "👍🏽",
    "1️⃣",
    "\u200d",
    "\u200b",
    "\u202e",
    "\u0301",
    "\ufe0f",
    "\U000E0067",
    "\uFFFD",
    " ",
    "\n",
    "\n\n",
    "\t",
    "\r\n",
    "*",
    "**",
    "_",
    "~~",
    "`",
    "```",
    "````",
    "> ",
    ">>>> ",
    "# ",
    "###### ",
    "- ",
    "1. ",
    "- [ ] ",
    "| a | b |\n|---|---|\n| c | d |\n",
    "[x](https://e.test/a)",
    "![i](https://e.test/i.png)",
    "![i](file:///etc/passwd)",
    "<b>",
    "</b>",
    "<img src=x>",
    "<script>",
    "&amp;",
    "&#0;",
    "\\",
    "https://",
    "http://例子.测试/路径",
    "https://e.test/a(b)).",
    "www.e.test",
    "mailto:a@b",
    "javascript:alert(1)",
    "data:text/html,x",
    "file:///tmp/x",
    "@",
    "@all",
    "@a",
    "(",
    ")",
    "[",
    "]",
    "<",
    ">",
    "|",
    "---\n",
    "***",
    "    code",
    "[^1]",
    "[^1]: n",
    "\\*",
    "<!--",
    "-->",
    "$$",
    "&",
    "%",
    "\u0000",
};

QString random_text(std::mt19937_64& rng, int atoms);

QString bounded_text(std::mt19937_64& rng, int atoms, int code_points)
{
    auto text = random_text(rng, atoms);
    auto units = text.toUcs4();
    if (units.size() > code_points)
    {
        units.resize(code_points);
    }
    return QString::fromUcs4(units.constData(), units.size());
}

QString random_text(std::mt19937_64& rng, int atoms)
{
    QString text;
    std::uniform_int_distribution<int> pick(0, kAtoms.size() - 1);
    for (int i = 0; i < atoms; ++i)
    {
        auto const& atom = kAtoms[pick(rng)];
        int repeat = rng() % 16 == 0 ? static_cast<int>(rng() % 400) + 1 : 1;
        for (int r = 0; r < repeat; ++r)
        {
            text += atom;
        }
    }
    if (rng() % 64 == 0)
    {
        text += QString(rng() % 2 ? 60000 : 3000, QChar(rng() % 2 ? '*' : '>'));
    }
    if (rng() % 32 == 0)
    {
        QString nest;
        int depth = static_cast<int>(rng() % 3000);
        for (int i = 0; i < depth; ++i)
        {
            nest += rng() % 2 ? "> " : "- ";
        }
        text = nest + text;
    }
    while (text.toUtf8().size() > 64 * 1024)
    {
        text.chop(text.size() / 8 + 1);
    }
    return text;
}

int atoms(std::mt19937_64& rng) { return static_cast<int>(rng() % 8 == 0 ? rng() % 2000 : rng() % 40); }

chat::poll_summary random_poll(std::mt19937_64& rng)
{
    chat::poll_summary poll;
    poll.revision = static_cast<std::int64_t>(rng() % 5);
    poll.closed = rng() % 2;
    poll.anonymous = rng() % 2;
    poll.multiple = rng() % 2;
    poll.quiz = rng() % 2;
    int count = 2 + static_cast<int>(rng() % 9);
    for (int i = 0; i < count; ++i)
    {
        poll.options.push_back({static_cast<std::int64_t>(rng() % 14) - 1,
                                static_cast<std::int64_t>(rng() % 4 == 0 ? std::numeric_limits<std::int64_t>::max() - rng() % 3 : rng() % 10),
                                bounded_text(rng, atoms(rng) % 30, 80).toStdString()});
    }
    poll.participants = static_cast<std::int64_t>(rng() % 4 == 0 ? 0 : rng() % 100);
    poll.correct = static_cast<std::int64_t>(rng() % 2048) - 1;
    poll.selection = static_cast<std::int64_t>(rng());
    poll.explanation = bounded_text(rng, atoms(rng) % 20, 200).toStdString();
    int voters = static_cast<int>(rng() % 5);
    for (int i = 0; i < voters; ++i)
    {
        poll.recent.push_back(
            {static_cast<std::int64_t>(rng() % 9), bounded_text(rng, 3, 32).toStdString(), bounded_text(rng, 2, 32).toStdString(), {}});
    }
    return poll;
}

message_data random_message(std::mt19937_64& rng, qint64 id)
{
    message_data item;
    item.id = id;
    item.conversation = 12;
    item.timestamp = rng() % 8 == 0 ? static_cast<qint64>(rng()) : 1600000000 + static_cast<qint64>(rng() % 100000000);
    item.from = 1 + static_cast<qint64>(rng() % 3);
    item.username = bounded_text(rng, rng() % 6, 32);
    item.text = random_text(rng, atoms(rng));
    item.markdown = rng() % 2;
    item.mention_all = rng() % 4 == 0;
    item.edited_at = rng() % 3 == 0 ? item.timestamp + 5 : 0;
    item.deleted = rng() % 12 == 0;
    item.client_id = static_cast<qint64>(rng() % 3);
    if (rng() % 3 == 0)
    {
        item.reply = {static_cast<qint64>(rng() % 50), bounded_text(rng, 3, 32), random_text(rng, atoms(rng)), 0, rng() % 5 == 0, 2};
    }
    if (rng() % 4 == 0)
    {
        item.forwarded_user = 3;
        item.forwarded_from = bounded_text(rng, 4, 32);
    }
    if (rng() % 4 == 0)
    {
        QStringList types = {"image/png", "image/jpeg", "video/mp4", "audio/mpeg", "application/pdf", "", "text/plain", "image/svg+xml"};
        item.attachment = attachment_data{random_text(rng, rng() % 20) + (rng() % 2 ? ".png" : ".exe"),
                                          types[rng() % types.size()],
                                          static_cast<qint64>(rng() % 4 == 0 ? std::numeric_limits<qint64>::max() - rng() % 3 : rng() % 100000000)};
        item.content = "attachment";
        item.caption = bounded_text(rng, atoms(rng) % 50, 1024);
    }
    if (rng() % 6 == 0)
    {
        item.content = rng() % 2 ? "poll" : random_text(rng, 2);
        item.text = bounded_text(rng, atoms(rng), 256);
        item.poll = random_poll(rng);
    }
    int reactions = static_cast<int>(rng() % 4);
    for (int i = 0; i < reactions; ++i)
    {
        item.reactions.push_back({bounded_text(rng, 1 + rng() % 3, 8), {1, 2, static_cast<qint64>(rng() % 9)}});
    }
    int mentions = static_cast<int>(rng() % 3);
    for (int i = 0; i < mentions; ++i)
    {
        item.mentions.push_back({static_cast<qint64>(rng() % 5), bounded_text(rng, rng() % 4, 32)});
    }
    return item;
}

void exercise_text(std::mt19937_64& rng, QString const& text, QFont const& font)
{
    message_links(text);
    http_message_url(text);
    emoji_formats(text, font);
    emoji_segments(text);
    grapheme_ends(text);
    grapheme_prefix(text, static_cast<qsizetype>(rng() % (text.size() + 3)) - 1);
    int width = rng() % 8 == 0 ? static_cast<int>(rng() % 3) - 1 : static_cast<int>(rng() % 900);
    message_markdown doc(text, font, width, {{1, "a"}, {2, random_text(rng, 2)}});
    doc.setTextWidth(width);
    doc.size();
    QImage image(320, 240, QImage::Format_ARGB32_Premultiplied);
    QPainter painter(&image);
    doc.draw_quote_guides(painter);
    doc.drawContents(&painter);
    paint_emoji_line(painter, QRect(0, 0, static_cast<int>(rng() % 400), 30), text, font, Qt::black, rng() % 2 ? Qt::AlignLeft : Qt::AlignRight);
    painter.end();
    for (int i = 0; i < 6; ++i)
    {
        QPointF point(static_cast<double>(rng() % 1000) - 50, static_cast<double>(rng() % 3000) - 50);
        doc.code_at(point);
        doc.code_for_link(QUrl(random_text(rng, 2)));
    }
}

}

int main(int argc, char** argv)
{
    QApplication app(argc, argv);
    QCoreApplication::setOrganizationName("acceptance");
    QCoreApplication::setApplicationName("content-fuzz");
    theme_manager::instance().load_settings();
    std::uint64_t seed = argc > 1 ? std::strtoull(argv[1], nullptr, 10) : 1;
    int iterations = argc > 2 ? std::atoi(argv[2]) : 200;
    std::mt19937_64 rng(seed);
    chat_widget chat({});
    chat.resize(1040, 700);
    chat.set_user("reader", 1);
    chat.set_connection_available(true);
    conversation_data conversation;
    conversation.id = 12;
    conversation.username = "target";
    conversation.kind = chat::conversation_kind::kGroup;
    chat.set_conversations({conversation});
    chat.open_conversation(conversation);
    chat.show();
    app.processEvents();
    auto* view = chat.findChild<QListView*>("messageList");
    qint64 slowest = 0;
    bool failed = false;
    auto report = [&](char const* stage, int iteration, qint64 elapsed, message_data const& message)
    {
        if (elapsed > slowest)
        {
            slowest = elapsed;
        }
        if (elapsed > 1000)
        {
            std::cout << "SLOW stage=" << stage << " iteration=" << iteration << " ms=" << elapsed << " len=" << message.text.size()
                      << " bytes=" << message.text.toUtf8().size() << " markdown=" << message.markdown << " attachment="
                      << (message.attachment ? message.attachment->media_type.toStdString() + "/" + std::to_string(message.attachment->size) : "-")
                      << " content=" << message.content.left(20).toStdString()
                      << " poll=" << (message.poll ? static_cast<int>(message.poll->options.size()) : -1) << " reply=" << message.reply.text.size()
                      << " reactions=" << message.reactions.size() << " mentions=" << message.mentions.size()
                      << " forwarded=" << message.forwarded_from.size() << " deleted=" << message.deleted << " ts=" << message.timestamp
                      << " head=" << message.text.left(120).simplified().toStdString() << std::endl;
        }
    };
    for (int iteration = 0; iteration < iterations; ++iteration)
    {
        auto message = random_message(rng, 1 + iteration);
        QElapsedTimer timer;
        timer.start();
        exercise_text(rng, message.text, view->font());
        report("text", iteration, timer.elapsed(), message);
        theme_manager::instance().set_appearance(rng() % 2 ? chat_appearance::kLight : chat_appearance::kDark);
        timer.restart();
        chat.set_messages(12, {message}, {}, history_page::kLatest, rng() % 2, false, std::nullopt);
        chat.resize(static_cast<int>(200 + rng() % 1400), static_cast<int>(200 + rng() % 900));
        app.processEvents();
        chat.grab();
        auto index = view->model()->index(0, 0);
        QStyleOptionViewItem option;
        option.initFrom(view);
        option.font = view->font();
        option.widget = view;
        option.rect = view->visualRect(index);
        for (int k = 0; k < 4; ++k)
        {
            message_delegate::link_at(
                option, index, QPoint(option.rect.left() + static_cast<int>(rng() % 900), option.rect.top() + static_cast<int>(rng() % 400)));
        }
        auto const first = timer.elapsed();
        report("view", iteration, first, message);
        if (first > 300)
        {
            timer.restart();
            chat.grab();
            auto const repaint = timer.elapsed();
            timer.restart();
            view->scrollToTop();
            app.processEvents();
            chat.grab();
            auto const scroll = timer.elapsed();
            timer.restart();
            chat.resize(chat.width() + 37, chat.height());
            app.processEvents();
            chat.grab();
            auto const relayout = timer.elapsed();
            std::cout << "  PHASES repaint_ms=" << repaint << " scroll_ms=" << scroll << " relayout_ms=" << relayout << std::endl;
            if (repaint > kRepaintBudgetMs || scroll > kRepaintBudgetMs)
            {
                std::cout << "FAIL repaint or scroll re-shaped unchanged text iteration=" << iteration << std::endl;
                failed = true;
            }
        }
    }
    if (failed)
    {
        return 1;
    }
    std::cout << "PASS content fuzz seed=" << seed << " iterations=" << iterations << " slowest_ms=" << slowest << std::endl;
    return 0;
}
