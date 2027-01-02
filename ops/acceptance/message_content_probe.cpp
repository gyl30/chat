#include "bot_commands.hpp"
#include "chat_widget.hpp"
#include "message_composer.hpp"
#include "message_selection_bar.hpp"
#include "conversation_model.hpp"
#include "client_bridge.hpp"
#include "download_tasks.hpp"
#include "message_delegate.hpp"
#include "message_list_view.hpp"
#include "message_card.hpp"
#include <QPainter>
#include "message_links.hpp"
#include "message_markdown.hpp"
#include <QAbstractTextDocumentLayout>
#include <QTextBlock>
#include "message_model.hpp"
#include "motion.hpp"
#include "popup_layer.hpp"
#include "theme_manager.hpp"
#include "theme.hpp"
#include "toast.hpp"
#include <QAnimationDriver>
#include <QApplication>
#include <QDialog>
#include <QClipboard>
#include <QDesktopServices>
#include <QKeyEvent>
#include <QInputMethodEvent>
#include <QPlainTextEdit>
#include <QLineEdit>
#include <QListView>
#include <QMenu>
#include <QMouseEvent>
#include <QTextBrowser>
#include <QTimer>
#include <QScrollBar>
#include <QSet>
#include <QStringListModel>
#include <QEventLoop>
#include <cassert>
#include <iostream>

static void check_popup_dismissal()
{
    struct animation_clock final : QAnimationDriver
    {
        qint64 now = 0;
        qint64 elapsed() const override { return now; }
        void start() override
        {
            now = 0;
            QAnimationDriver::start();
        }
        void step(int ms)
        {
            QApplication::processEvents();
            now += ms;
            advance();
            QApplication::processEvents();
        }
    } clock;
    struct test_dialog final : QDialog
    {
        using QDialog::QDialog;
        QColor color = Qt::green;
        void paintEvent(QPaintEvent*) override { QPainter(this).fillRect(rect(), color); }
    };
    clock.install();
    QWidget host;
    host.resize(820, 540);
    popup_layer layer(host);
    host.show();
    test_dialog dialog(&host);
    dialog.resize(600, 360);
    layer.present(dialog);
    dialog.show();
    clock.step(0);
    clock.step(motion::kStandardMs);
    auto const center = dialog.geometry().center() * host.devicePixelRatioF();
    assert(host.grab().toImage().pixelColor(center) == Qt::green);
    test_dialog child(&dialog);
    child.color = Qt::red;
    child.resize(320, 200);
    layer.present(child);
    for (int elapsed : {motion::kStandardMs, motion::kStandardMs / 2})
    {
        child.show();
        clock.step(0);
        clock.step(elapsed);
        auto const covering = host.grab().toImage().pixelColor(center);
        assert(covering.red() > covering.green());
        child.reject();
        clock.step(0);
        assert(layer.top() == &dialog);
        assert(host.grab().toImage().pixelColor(center) == Qt::green);
    }
    dialog.close();
    for (int step : {0, motion::kFastMs / 2})
    {
        clock.step(step);
        auto const image = host.grab().toImage();
        assert(!layer.top());
        assert(image.pixelColor(center) == image.pixelColor(0, 0));
        assert(!layer.isVisible() || layer.testAttribute(Qt::WA_TransparentForMouseEvents));
    }
    clock.step(motion::kFastMs);
    assert(!layer.isVisible());
    clock.uninstall();
}

static void check_sidebar_status(chat_widget& chat, conversation_data item)
{
    chat.close_conversation(item.id);
    item.unread = 120;
    item.pinned = true;
    item.unread_mention = true;
    item.notifications = chat::notification_level::kMuted;
    item.mute_until = QDateTime::currentMSecsSinceEpoch() + 3600000;
    chat.apply_conversations({.user = chat.self_user(), .complete = true, .conversations = {item}});
    auto* list = chat.findChild<QListView*>("conversationList");
    auto index = list->model()->index(0, 0);
    auto description = index.data(Qt::AccessibleTextRole).toString();
    for (QString label : {"已置顶", "免打扰", "有人提及你", "120 条未读消息"})
    {
        assert(description.contains(label));
    }
    QTimer::singleShot(0,
                       list,
                       [&]
                       {
                           auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget());
                           assert(menu);
                           auto actions = menu->actions();
                           auto notify = std::ranges::find_if(actions, [](auto* action) { return action->text() == "通知"; });
                           assert(notify != actions.end());
                           QMenu* levels = (*notify)->menu();
                           levels->aboutToShow();
                           assert(levels->actions().last()->isChecked() && levels->actions().last()->text().startsWith("免打扰至"));
                           chat.set_notifications(item.id, chat::notification_level::kMuted, QDateTime::currentMSecsSinceEpoch() - 1);
                           assert(levels->actions().first()->isChecked() && !levels->actions().last()->isVisible());
                           assert(!index.data(conversation_model::kMutedRole).toBool());
                           menu->close();
                       });
    emit list->customContextMenuRequested(list->visualRect(index).center());
    item.unread = 0;
    item.unread_mention = false;
    item.marked_unread = true;
    chat.apply_conversations({.user = chat.self_user(), .complete = true, .conversations = {item}});
    description = list->model()->index(0, 0).data(Qt::AccessibleTextRole).toString();
    assert(description.contains("已标记未读") && !description.contains("条未读消息"));
}

static void check_history_merge_notifications()
{
    auto make_message = [](qint64 id)
    {
        message_data message;
        message.id = id;
        message.conversation = 7;
        message.from = 2;
        message.text = QString::number(id);
        return message;
    };
    message_model model;
    model.reset(7);
    QList<message_data> recent;
    for (int id = 101; id <= 340; ++id)
    {
        recent.push_back(make_message(id));
    }
    model.merge_messages(std::move(recent));
    QPersistentModelIndex selected(model.message_index(150));
    int insertions = 0, inserted = 0, changed = 0;
    QObject::connect(&model,
                     &QAbstractItemModel::rowsInserted,
                     [&insertions, &inserted](auto const&, int first, int last)
                     {
                         ++insertions;
                         inserted += last - first + 1;
                     });
    QObject::connect(
        &model, &QAbstractItemModel::dataChanged, [&changed](auto const& first, auto const& last) { changed += last.row() - first.row() + 1; });
    QList<message_data> previous;
    for (int id = 61; id <= 120; ++id)
    {
        previous.push_back(make_message(id));
    }
    model.merge_messages(std::move(previous));
    std::cout << "History: 240 loaded + 60 page, insert notifications=" << insertions << ", rows inserted=" << inserted
              << ", notified existing rows=" << changed << std::endl;
    assert(insertions == 1 && inserted == 40 && changed <= 2);
    assert(selected.isValid() && selected.row() == 89 && selected.data(message_model::kIdRole).toLongLong() == 150);

    auto reply = make_message(400);
    reply.reply = {150, "peer", "150", 0, false, 2};
    assert(model.add_message(reply));
    auto edit = make_message(150);
    edit.edited_at = 20;
    edit.text = "new quote";
    model.begin_page();
    model.update_message(edit);
    changed = 0;
    auto stale = make_message(150);
    model.merge_messages({stale, reply});
    assert(changed == 0 && selected.data(message_model::kTextRole) == "new quote");
    assert(model.message_index(400).data(message_model::kReplyTextRole).toString().endsWith("new quote"));
}

static void check_download_notification_scope()
{
    client_bridge client;
    auto& tasks = client.downloads();
    message_model model;
    model.reset(9);
    model.set_downloads(tasks);
    for (int id = 1; id <= 3; ++id)
    {
        message_data message;
        message.id = id;
        message.conversation = 9;
        message.attachment = attachment_data{QStringLiteral("file.txt"), QStringLiteral("application/octet-stream"), 1024};
        assert(model.add_message(std::move(message)));
    }
    download_tasks::task kRunning{};
    kRunning.source = {9, 2};
    kRunning.path = "same.txt";
    auto completed = kRunning;
    completed.source.message = 1;
    completed.status = download_tasks::state::kCompleted;
    tasks.tasks_.insert(1, completed);
    tasks.tasks_.insert(2, kRunning);
    QList<qint64> notified;
    QObject::connect(&model,
                     &QAbstractItemModel::dataChanged,
                     [&notified](auto const& from, auto const&) { notified.push_back(from.data(message_model::kIdRole).toLongLong()); });

    tasks.progress(2, 0, 10'000'000, 900'000'000);
    tasks.progress(2, 0, 10'000'001, 900'000'000);
    std::cout << "Downloads: 3 file rows, notifications for two equivalent samples=" << notified.size() << std::endl;
    assert(notified == QList<qint64>{2});
    notified.clear();
    tasks.finish(2, 0, {});
    std::ranges::sort(notified);
    assert((notified == QList<qint64>{1, 2}));
    assert(tasks.tasks_.value(1).status == download_tasks::state::kReplaced);
    kRunning.source.item = 1;
    tasks.tasks_.insert(3, kRunning);
    kRunning.source = {10, 2};
    tasks.tasks_.insert(4, kRunning);
    notified.clear();
    for (qint64 id : {3, 4})
    {
        tasks.progress(id, 0, 100, 1000);
    }
    assert(notified.isEmpty());
}

static void check_display_roles()
{
    message_model model;
    model.set_self_user(1);
    model.reset(1);
    message_data m;
    m.conversation = 1;
    auto check = [&](QString text)
    {
        ++m.id;
        m.text = text;
        assert(model.add_message(m));
        auto index = model.index(model.rowCount() - 1);
        auto body = index.data(message_model::kTextRole);
        assert(body.isValid() && index.data(Qt::DisplayRole) == body);
        assert(index.data(message_model::kPollRole).isValid() == (m.poll.has_value() && !m.deleted));
        return body.toString();
    };
    assert(check("普通文本") == "普通文本");
    model.set_members({member_data{.id = 2, .username = "bob", .avatar = {}, .nickname = "小波"}});
    assert(model.set_reactions(m.id, 1, {reaction_data{QStringLiteral("👍"), {1, 2, 99}}}));
    assert(model.message_index(m.id).data(message_model::kReactionNamesRole).toStringList() == QStringList{QStringLiteral("我、小波、用户 99")});
    m.markdown = true;
    assert(check("**源文**") == "**源文**");
    m.markdown = false;
    m.attachment = attachment_data{"photo.png", "image/png", 1024};
    assert(check("photo.png") == "图片：photo.png\n1.0 KiB");
    m.attachment = attachment_data{"file.bin", "application/octet-stream", 2048};
    assert(check("file.bin") == "文件：file.bin\n2.0 KiB");
    m.attachment.reset();
    m.content = "bundle";
    assert(check("聊天记录") == "聊天记录");
    m.content = "poll";
    m.poll = chat::poll_summary{1, false, {{1, 0, "选项"}}};
    assert(check("问题") == "问题");
    m.poll->multiple = true;
    m.poll->selection = 1;
    m.poll->revision = 2;
    model.set_poll(m.id, *m.poll);
    auto retracted = *m.poll;
    retracted.selection = 0;
    retracted.multiple = true;
    retracted.revision++;
    model.set_poll(m.id, retracted);
    model.set_poll_draft(m.id, 1);
    model.merge_messages({m});
    assert(model.message_index(m.id).data(message_model::kPollDraftRole).toLongLong() == 1);

    m.deleted = true;
    assert(check("问题") == "消息已撤回");
    m = {};
    m.client_id = 42;
    m.text = "本地正文";
    for (bool failed : {false, true})
    {
        model.set_pending({{m, failed, {}, !failed}});
        auto index = model.index(model.rowCount() - 1);
        assert(index.data(Qt::DisplayRole).toString() == m.text && index.data(message_model::kTextRole).toString() == m.text);
        assert(!index.data(message_model::kPollRole).isValid());
    }
    for (bool group : {false, true})
    {
        model.reset(1, group ? chat::conversation_kind::kGroup : chat::conversation_kind::kDirect);
        model.set_members({member_data{.id = 2, .username = "bob", .avatar = {}}, member_data{.id = 3, .username = "carol", .avatar = {}}});
        message_data outgoing_message;
        outgoing_message.id = 1;
        outgoing_message.conversation = 1;
        outgoing_message.from = 1;
        outgoing_message.username = QStringLiteral("alice");
        outgoing_message.timestamp = 1736942400000;
        outgoing_message.text = QStringLiteral("正文末行较短");
        assert(model.add_message(outgoing_message));
        auto incoming_message = outgoing_message;
        incoming_message.id = 2;
        incoming_message.from = 2;
        incoming_message.username = QStringLiteral("bob");
        incoming_message.text = QStringLiteral("对方的消息");
        assert(model.add_message(incoming_message));
        message_delegate delegate;
        QStyleOptionViewItem option;
        option.rect = QRect(0, 0, 640, 400);
        const auto outgoing = model.index(0);
        const auto incoming = model.index(1);
        const auto original_size = delegate.sizeHint(option, outgoing);
        assert(!outgoing.data(message_model::kReadRole).toBool());
        assert(!incoming.data(message_model::kReadRole).isValid());
        model.set_read_message(2, 1);
        assert(outgoing.data(message_model::kReadRole).toBool());
        assert(delegate.sizeHint(option, outgoing) == original_size);
        assert(!outgoing.data(Qt::AccessibleTextRole).toString().contains(QStringLiteral("已读 1 人")));
        assert(outgoing.data(message_model::kReadMembersRole).toBool() == group);
        if (group)
        {
            assert(model.read_members(1).size() == 1 && model.read_members(1).front().id == 2);
        }
    }
    m.from = 1;
    m.conversation = 1;
    for (bool group : {false, true})
    {
        model.reset(1, group ? chat::conversation_kind::kGroup : chat::conversation_kind::kDirect);
        for (auto state : {message_model::kWaiting, message_model::kSending, message_model::kFailed})
        {
            for (bool attachment : {false, true})
            {
                m.attachment = attachment ? std::optional{attachment_data{"photo.png", "image/png", 1024}} : std::nullopt;
                model.set_pending({{m, state == message_model::kFailed, {}, state == message_model::kWaiting}});
                auto local = model.index(0);
                assert(local.data(message_model::kSendStateRole).toInt() == state);
                assert(!local.data(message_model::kReadRole).isValid() && !local.data(message_model::kReadMembersRole).isValid());
            }
        }
        model.set_pending({});
        m.id = 100;
        assert(model.add_message(m));
        auto sent = model.index(0);
        assert(sent.data(message_model::kSendStateRole).toInt() == message_model::kSent);
        assert(sent.data(message_model::kReadRole).isValid() && !sent.data(message_model::kReadRole).toBool());
        model.set_read_message(2, m.id);
        if (group)
        {
            assert(!sent.data(message_model::kReadRole).toBool());
            model.set_members({member_data{.id = 2, .username = "bob", .avatar = {}}});
        }
        assert(sent.data(message_model::kReadRole).toBool());
    }
}

static void check_code_cards(QFont const& font)
{
    QString const source = QStringLiteral(
                               "    indented code\n\n~~~cpp\nfirst\n- ~~~\n    ~~~\n~~~\n~~~cpp\n  second 中文\n\nlast\n~~~\n"
                               "> ```sh\n> echo foo\n> ```\n\n- list\n  ```\n  nested\n  ```\n\n"
                               "````text\n```\n%1\n````\n[伪造入口](chat-copy:1)")
                               .arg(QString(180, u'x'));
    message_markdown doc(source, font, 240, {});
    QStringList const expected{
        "indented code", "first\n- ~~~\n    ~~~", "  second 中文\n\nlast", "echo foo", "nested", QStringLiteral("```\n") + QString(180, u'x')};
    QStringList const headers{"", "cpp", "cpp", "sh", "", "text"};
    QList<message_code> blocks;
    QList<QRect> labels;
    int number = 0;
    for (auto b = doc.begin(); b.isValid(); b = b.next())
    {
        for (auto it = b.begin(); !it.atEnd(); ++it)
        {
            auto f = it.fragment();
            if (!f.charFormat().isAnchor())
            {
                continue;
            }
            assert(number < expected.size() && f.text() == QStringLiteral("复制代码"));
            assert(b.text().chopped(f.length()).trimmed() == headers[number]);
            auto rect = doc.documentLayout()->blockBoundingRect(b);
            auto line = b.layout()->lineForTextPosition(f.position() - b.position());
            QPointF point = rect.topLeft() + QPointF(line.cursorToX(f.position() - b.position() + 1), line.y() + line.height() / 2);
            QUrl link(doc.documentLayout()->anchorAt(point));
            const auto copy = doc.code_for_link(link);
            assert(copy.frame >= 0 && copy.text == expected[number]);
            auto code = doc.documentLayout()->blockBoundingRect(b.next());
            assert(doc.code_at(code.topLeft() + QPointF(3, 5)) == copy);
            blocks.append(copy);
            labels.append(rect.toAlignedRect());
            ++number;
        }
    }
    assert(number == expected.size() && doc.size().width() <= 240);
    QStringListModel rows({source, source});
    message_list_view view(nullptr);
    toast feedback(view);
    auto render = [&](int row)
    {
        QImage image(doc.size().toSize(), QImage::Format_RGB32);
        image.fill(themed("surface"));
        QPainter painter(&image);
        doc.drawContents(&painter);
        view.code_copies_.paint(painter, doc, rows.index(row));
        painter.end();
        return image;
    };
    const auto initial = render(0);
    view.code_copies_.copy(blocks[0], feedback, rows.index(0));
    const auto first = render(0);
    assert(first.copy(labels[0]) != initial.copy(labels[0]));
    assert(first.copy(labels[1]) == initial.copy(labels[1]));
    view.code_copies_.copy(blocks[1], feedback, rows.index(0));
    const auto both = render(0);
    assert(both.copy(labels[0]) == first.copy(labels[0]));
    assert(both.copy(labels[1]) != first.copy(labels[1]));
    assert(render(1) == initial);
}

static void check_channel_posts()
{
    message_model model;
    model.set_self_user(1);
    model.reset(7, chat::conversation_kind::kChannel);
    message_data post;
    post.conversation = 7;
    post.timestamp = 1736942400000;
    post.text = QStringLiteral("频道时间条 · 普通文本与 Markdown");
    for (int id = 1; id <= 9; ++id)
    {
        post.id = id;
        post.from = id == 9 ? 1 : 2;
        post.edited_at = id == 9 ? post.timestamp + 5000 : 0;
        assert(model.add_message(post));
    }
    model.set_read_message(2, 9);
    const auto own = model.index(8);
    assert(own.data(message_model::kChannelRole).toBool());
    assert(!own.data(message_model::kReadRole).toBool());
    const auto summary = own.data(Qt::AccessibleTextRole).toString();
    assert(!summary.contains("已读") && !summary.contains("已编辑"));
    message_delegate delegate;
    for (int width : {360, 960})
    {
        QStyleOptionViewItem option;
        option.rect = QRect(0, 0, width, 1);
        auto draw = [&](QModelIndex const& index)
        {
            option.rect.setHeight(delegate.sizeHint(option, index).height());
            QImage image(option.rect.size(), QImage::Format_RGB32);
            image.fill(Qt::magenta);
            QPainter painter(&image);
            delegate.paint(&painter, option, index);
            painter.end();
            return image;
        };
        const auto image = draw(own);
        assert(image == draw(model.index(1)));
        QSet<QRgb> backgrounds;
        for (int row = 1; row <= 7; ++row)
        {
            const auto post_image = draw(model.index(row));
            const auto color = post_image.pixelColor(0, post_image.height() - 1);
            assert(color != themed("surface"));
            assert(color == post_image.pixelColor(width - 1, post_image.height() - 1));
            backgrounds.insert(color.rgb());
        }
        assert(backgrounds.size() == 7);
        assert(message_delegate::on_separator(option, own, {width / 2, 10}));
        assert(!message_delegate::on_separator(option, own, {width / 2, image.height() - 1}));
        for (const auto x : {0, width - 1})
        {
            assert(image.pixelColor(x, 10) == themed("canvas"));
        }
    }
}

static void check_multiline_selection(bool markdown, bool channel = false)
{
    chat_widget chat({});
    chat.resize(1040, 700);
    chat.set_user("reader", 1);
    chat.set_connection_available(true);
    conversation_data conversation;
    conversation.id = 7;
    conversation.kind = channel ? chat::conversation_kind::kChannel : chat::conversation_kind::kDirect;
    conversation.username = "target";
    chat.apply_conversations({.user = 1, .complete = true, .conversations = {conversation}});
    chat.open_conversation(conversation);
    message_data item;
    item.id = 1;
    item.conversation = 7;
    item.from = 2;
    item.timestamp = 1700000000000LL;
    item.markdown = markdown;
    const QString first = QStringLiteral("https://example.test/first");
    const QString third = QStringLiteral("https://example.test/third");
    const QString code = QStringLiteral("  echo one\n\n  # 中文");
    item.text = QStringLiteral("long wrapped line ").repeated(640) + QStringLiteral("\n\n");
    if (markdown)
    {
        item.text += QStringLiteral("~~~sh\n%1\n~~~\n\n").arg(code);
    }
    item.text += markdown ? QStringLiteral("[first](%1)\n\n**second**\n\n[third](%2)").arg(first, third)
                          : first + QStringLiteral("\nsecond\n") + third;
    chat.set_messages(7, {item}, {}, history_page::kLatest, false, false, {}, true, false);
    auto& view = *chat.findChild<message_list_view*>("messageList");
    auto font = view.font();
    font.setPixelSize(14);
    view.setFont(font);
    chat.show();
    chat.activateWindow();
    QApplication::processEvents();
    view.scrollToBottom();
    QApplication::processEvents();
    const int scroll = view.verticalScrollBar()->value();
    assert(scroll > view.height());
    const auto index = view.model()->index(0, 0);
    QStyleOptionViewItem option;
    view.initViewItemOption(&option);
    option.rect = view.visualRect(index);
    auto const& sizes = chat_theme::metrics().message;
    const int x = option.rect.left() + (channel ? 20 : sizes.side_margin + sizes.avatar_skip + sizes.padding_horizontal) + 1;
    auto link_start = [&](QUrl const& url)
    {
        QRect link;
        for (int y = 0; y < view.viewport()->height(); ++y)
        {
            if (message_delegate::link_at(option, index, {x, y}) == url)
            {
                link |= QRect(x, y, 1, 1);
            }
        }
        assert(!link.isEmpty());
        return link.center();
    };
    auto mouse = [&](QEvent::Type type, QPoint point)
    {
        const auto button = type == QEvent::MouseMove ? Qt::NoButton : Qt::LeftButton;
        const auto buttons = type == QEvent::MouseButtonRelease ? Qt::NoButton : Qt::LeftButton;
        QMouseEvent event(type, point, view.viewport()->mapToGlobal(point), button, buttons, Qt::NoModifier);
        QApplication::sendEvent(view.viewport(), &event);
    };
    const auto start = link_start(QUrl(first));
    const auto end = link_start(QUrl(third));
    auto* delegate = static_cast<message_delegate*>(view.itemDelegate());
    if (markdown)
    {
        auto render = [&]
        {
            QImage result(view.viewport()->size(), QImage::Format_RGB32);
            result.fill(Qt::transparent);
            QPainter painter(&result);
            delegate->paint(&painter, option, index);
            painter.end();
            return result;
        };
        const auto image = render();
        QRect label;
        const auto ink = themed("link").rgb();
        for (int y = 0; y < start.y(); ++y)
        {
            for (int x = image.width() / 2; x < image.width(); ++x)
            {
                if (image.pixel(x, y) == ink)
                {
                    label |= QRect(x, y, 1, 1);
                }
            }
        }
        assert(!label.isEmpty());
        auto click = [&]
        {
            QApplication::clipboard()->setText("before");
            mouse(QEvent::MouseButtonPress, label.center());
            mouse(QEvent::MouseButtonRelease, label.center());
            assert(QApplication::clipboard()->text() == code);
        };
        click();
        auto* feedback = chat.findChild<QLabel*>("toastText");
        assert(feedback && !feedback->isVisible());
        const auto copied = render();
        assert(image.copy(label) != copied.copy(label));
        if (channel)
        {
            auto wait = [](int ms)
            {
                QEventLoop loop;
                QTimer::singleShot(ms, Qt::PreciseTimer, &loop, &QEventLoop::quit);
                loop.exec();
            };
            wait(900);
            click();
            wait(850);
            assert(render() == copied);
            wait(800);
            assert(render() == image);
        }
    }
    for (bool reverse : {false, true})
    {
        mouse(QEvent::MouseButtonPress, reverse ? end : start);
        mouse(QEvent::MouseMove, (start + end) / 2);
        QEventLoop loop;
        QTimer::singleShot(QApplication::doubleClickInterval() + 250, &loop, &QEventLoop::quit);
        loop.exec();
        assert(view.verticalScrollBar()->value() == scroll);
        mouse(QEvent::MouseMove, reverse ? start : end);
        mouse(QEvent::MouseButtonRelease, reverse ? start : end);
        QKeyEvent copy(QEvent::KeyPress, Qt::Key_C, Qt::ControlModifier);
        QApplication::sendEvent(&view, &copy);
        const auto expected = (markdown ? QStringLiteral("first") : first) + QStringLiteral("\nsecond\n");
        assert(delegate->selected_text(index, view) == expected);
        assert(QApplication::clipboard()->text() == expected);
    }
    mouse(QEvent::MouseButtonDblClick, end);
    assert(delegate->selected_text(index, view) == (markdown ? QStringLiteral("third") : QStringLiteral("https")));
}

static void check_message_avatars(QListView& view, message_delegate& delegate)
{
    int clicks = 0;
    auto connection = QObject::connect(&delegate, &message_delegate::avatar_clicked, [&] { ++clicks; });
    view.setSelectionMode(QAbstractItemView::NoSelection);
    for (bool group : {false, true})
    {
        message_model model;
        model.set_self_user(1);
        model.reset(7, group ? chat::conversation_kind::kGroup : chat::conversation_kind::kDirect);
        for (int i = 0; i < 5; ++i)
        {
            message_data item;
            item.id = i + 1;
            item.conversation = 7;
            item.from = i < 2 || i == 4 ? 1 : 2;
            item.timestamp = 1700000000000LL + i;
            item.username = item.from == 1 ? QStringLiteral("alice") : QStringLiteral("bob");
            item.text = QStringLiteral("连续消息");
            item.deleted = i == 4;
            assert(model.add_message(item));
        }
        for (int i = 0; i < model.rowCount(); ++i)
        {
            const auto index = model.index(i, 0);
            QStyleOptionViewItem option;
            option.initFrom(&view);
            option.state.setFlag(QStyle::State_MouseOver, false);
            option.widget = &view;
            option.rect = QRect(0, 0, 420, 1);
            option.rect.setHeight(delegate.sizeHint(option, index).height());
            const int half = chat_theme::metrics().message.avatar / 2;
            const int left = chat_theme::metrics().message.side_margin + half;
            const QPoint point(index.data(message_model::kOutgoingRole).toBool() ? option.rect.right() - left : left,
                               option.rect.bottom() - chat_theme::metrics().message.margin_bottom - half);
            const bool visible = i == 1 || i == 3;
            const auto before = clicks;
            QMouseEvent release(QEvent::MouseButtonRelease, point, view.viewport()->mapToGlobal(point), Qt::LeftButton, Qt::NoButton, Qt::NoModifier);
            assert(delegate.editorEvent(&release, &model, option, index) == visible && clicks == before + visible);

            QImage image(option.rect.size(), QImage::Format_RGB32);
            image.fill(themed("canvas"));
            QPainter painter(&image);
            delegate.paint(&painter, option, index);
            painter.end();
            assert((image.pixelColor(point) != themed("canvas")) == visible);
        }
    }
    QObject::disconnect(connection);
}

static void check_card_actions(QListView& view, message_delegate& delegate)
{
    message_model model;
    model.set_self_user(1);
    model.reset(7, chat::conversation_kind::kGroup);
    message_data item;
    item.conversation = 7;
    item.from = 2;
    for (auto kind : {QStringLiteral("bundle"), QStringLiteral("poll")})
    {
        item.id++;
        item.content = kind;
        item.text = kind == QStringLiteral("poll") ? QStringLiteral("测试问题") : QStringLiteral("聊天记录\nA：正文\n共 2 条聊天记录");
        if (kind == QStringLiteral("poll"))
        {
            item.poll = chat::poll_summary{1, true, {{1, 1, "A"}, {2, 0, "B"}}};
            item.poll->anonymous = false;
            item.poll->participants = 1;
        }
        assert(model.add_message(item));
        auto index = model.index(model.rowCount() - 1);
        QStyleOptionViewItem option;
        option.initFrom(&view);
        option.widget = &view;
        option.rect = QRect(0, 0, 620, 1);
        option.rect.setHeight(delegate.sizeHint(option, index).height());
        QImage image(option.rect.size(), QImage::Format_RGB32);
        image.fill(themed("canvas"));
        QPainter painter(&image);
        delegate.paint(&painter, option, index);
        painter.end();
        QPoint link(-1, -1);
        for (int y = image.height() - 1; y >= 0 && link.x() < 0; --y)
        {
            for (int x = image.width() - 1; x >= 0; --x)
            {
                if (image.pixelColor(x, y) == themed("link"))
                {
                    link = {x, y};
                    break;
                }
            }
        }
        assert(link.x() >= 0);
        QMouseEvent release(QEvent::MouseButtonRelease, link, view.viewport()->mapToGlobal(link), Qt::LeftButton, Qt::NoButton, Qt::NoModifier);
        int opened = 0;
        auto const signal = QObject::connect(&delegate,
                                             &message_delegate::content_clicked,
                                             [&](QModelIndex const& clicked)
                                             {
                                                 assert(clicked == index);
                                                 ++opened;
                                             });
        view.setSelectionMode(QAbstractItemView::ExtendedSelection);
        assert(!delegate.editorEvent(&release, &model, option, index) && opened == 0);
        view.setSelectionMode(QAbstractItemView::NoSelection);
        assert(delegate.editorEvent(&release, &model, option, index) && opened == 1);
        QObject::disconnect(signal);
    }
}

static void check_editor_reflow(chat_widget& chat)
{
    auto* edit = chat.findChild<QPlainTextEdit*>("messageEdit");
    edit->setPlainText(QStringLiteral("第一行\n第二行\n第三行"));
    edit->setFocus();
    auto cursor = edit->textCursor();
    cursor.setPosition(0);
    cursor.setPosition(3, QTextCursor::KeepAnchor);
    edit->setTextCursor(cursor);
    for (int width : {1280, 980, 1080, 1280})
    {
        chat.resize(width, 640);
        QApplication::processEvents();
        assert(edit->width() >= 240 && edit->hasFocus() && edit->textCursor().selectedText() == QStringLiteral("第一行"));
    }
    cursor.clearSelection();
    edit->setTextCursor(cursor);
    QInputMethodEvent preedit(QStringLiteral("pinyin"), {});
    QApplication::sendEvent(edit, &preedit);
    chat.resize(980, 640);
    QApplication::processEvents();
    assert(edit->textCursor().block().layout()->preeditAreaText() == QStringLiteral("pinyin") && edit->hasFocus());
    int sends = 0;
    auto connection = QObject::connect(&chat.composer(), &message_composer::send_message_requested, [&] { ++sends; });
    QKeyEvent enter(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
    auto before = edit->toPlainText();
    QApplication::sendEvent(edit, &enter);
    assert(sends == 0 && edit->toPlainText() == before);
    QObject::disconnect(connection);
    QInputMethodEvent cancel;
    QApplication::sendEvent(edit, &cancel);
}

static void check_send_clears_after_input_method(chat_widget& chat)
{
    auto* edit = chat.findChild<QPlainTextEdit*>("messageEdit");
    edit->setPlainText(QStringLiteral("回车发送"));
    edit->setFocus();
    qint64 sent = 0;
    auto connection = QObject::connect(&chat.composer(),
                                       &message_composer::send_message_requested,
                                       [&](qint64, QString, qint64, qint64 client_id) { sent = client_id; });
    QKeyEvent enter(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
    QApplication::sendEvent(edit, &enter);
    QObject::disconnect(connection);
    assert(sent != 0);
    QInputMethodEvent cursor(QString{}, {QInputMethodEvent::Attribute(QInputMethodEvent::Cursor, 0, 1, QVariant())});
    QApplication::sendEvent(edit, &cursor);
    chat.composer().finish_text_save(sent, {});
    assert(edit->toPlainText().isEmpty());
}

int main(int argc, char** argv)
{
    QApplication app(argc, argv);
    check_display_roles();
    check_history_merge_notifications();
    check_download_notification_scope();
    QCoreApplication::setOrganizationName("acceptance");
    QCoreApplication::setApplicationName("message-content");
    theme_manager::instance().load_settings();
    check_popup_dismissal();
    const auto original = app.font();
    auto large = original;
    large.setPixelSize(24);
    app.setFont(large);
    check_multiline_selection(false);
    check_multiline_selection(true);
    check_multiline_selection(true, true);
    app.setFont(original);
    std::cout << "PASS scrolled plain text and Markdown, delayed cross-line drags in both directions, clipboard and word selection\n";
    chat_widget chat({});
    chat.resize(1040, 700);
    chat.set_user("reader", 1);
    chat.set_connection_available(true);
    conversation_data conversation;
    conversation.id = 12;
    conversation.username = "target";
    chat.apply_conversations({.user = chat.self_user(), .complete = true, .conversations = {conversation}});
    chat.open_conversation(conversation);
    message_data item;
    item.id = 45;
    item.conversation = 12;
    item.timestamp = 1600000000;
    item.from = 2;
    item.username = "target";
    QString const long_url = "https://example.test/" + QString(95, 'a');
    item.text = QStringLiteral("看http://例子.测试/猫。\n") + long_url + QStringLiteral("，还有 file:///tmp/f javascript:void(0) data:text/plain,x");
    chat.set_messages(12, {item}, {}, history_page::kLatest, false, false, {}, true, false);
    chat.show();
    app.processEvents();
    chat.activateWindow();
    app.processEvents();
    check_editor_reflow(chat);
    check_send_clears_after_input_method(chat);
    auto* search = chat.findChild<QLineEdit*>("conversationSearchEdit");
    search->setText("needle");
    auto* editor = chat.findChild<QPlainTextEdit*>("messageEdit");
    editor->setFocus();
    QKeyEvent global_search(QEvent::KeyPress, Qt::Key_F, Qt::ControlModifier | Qt::ShiftModifier);
    QApplication::sendEvent(editor, &global_search);
    assert(chat.focusWidget() == search && search->selectedText() == "needle");
    search->clear();
    chat.composer().set_control_enter_send(true);
    assert(editor->accessibleDescription().contains("Ctrl+Enter") && editor->toolTip().isEmpty());
    chat.composer().set_control_enter_send(false);
    auto* view = chat.findChild<QListView*>("messageList");
    auto* delegate = qobject_cast<message_delegate*>(view->itemDelegate());
    auto index = view->model()->index(0, 0);
    assert(index.data(message_model::kTextRole).toString() == item.text);
    QTextBrowser receiver;
    QUrl opened;
    QObject::connect(&receiver, &QTextBrowser::sourceChanged, [&](QUrl const& url) { opened = url; });
    QDesktopServices::setUrlHandler("http", &receiver, "sourceChanged");
    QDesktopServices::setUrlHandler("https", &receiver, "sourceChanged");
    for (auto theme : {chat_appearance::kLight, chat_appearance::kDark})
    {
        theme_manager::instance().set_appearance(theme);
        check_channel_posts();
        auto ranges = message_links(item.text);
        assert(ranges.size() == 2 && ranges.front().format.foreground().color() == themed("link"));
        assert(message_links("xhttps://bad http:// https:///missing file:///x").empty());
        assert(message_links("https://example.test/a(b)).").front().format.anchorHref() == "https://example.test/a(b)");
        auto punctuated = message_links(QStringLiteral("https://例子.测试/路径：补充说明；https://example.test/end…"));
        assert(punctuated.size() == 2 && QUrl(punctuated.front().format.anchorHref()).path() == QStringLiteral("/路径") &&
               QUrl(punctuated.back().format.anchorHref()).path() == QStringLiteral("/end"));
        QStyleOptionViewItem option;
        option.initFrom(view);
        option.font = view->font();
        option.widget = view;
        option.rect = view->visualRect(index);
        QPoint target;
        QSet<int> lines;
        for (int y = option.rect.top(); y <= option.rect.bottom(); y += 3)
        {
            for (int x = option.rect.left(); x <= option.rect.right(); x += 11)
            {
                auto url = message_delegate::link_at(option, index, {x, y});
                if (url == QUrl(long_url))
                {
                    lines.insert(y);
                    target = {x, y};
                }
            }
        }
        assert(!lines.empty() &&
               (*std::max_element(lines.begin(), lines.end()) - *std::min_element(lines.begin(), lines.end())) > view->fontMetrics().height());
        QMouseEvent release(QEvent::MouseButtonRelease, target, view->viewport()->mapToGlobal(target), Qt::LeftButton, Qt::NoButton, Qt::NoModifier);
        opened.clear();
        assert(delegate->editorEvent(&release, view->model(), option, index) && opened == QUrl(long_url));
        chat.selection_->set_selecting(true);
        opened.clear();
        assert(!delegate->editorEvent(&release, view->model(), option, index) && opened.isEmpty());
        chat.selection_->set_selecting(false);
        QTimer::singleShot(0,
                           []
                           {
                               auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget());
                               assert(menu);
                               for (auto* action : menu->actions())
                               {
                                   if (action->text() == QStringLiteral("复制链接"))
                                   {
                                       menu->setActiveAction(action);
                                       QKeyEvent enter(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
                                       QApplication::sendEvent(menu, &enter);
                                       return;
                                   }
                               }
                               assert(false);
                           });
        chat.show_message_menu(target);
        assert(QApplication::clipboard()->text() == long_url);
    }
    auto const md = QStringLiteral(
        "# 题目\n\n**粗体** *斜体* ~~删除~~ 😀\n\n[网页](https://example.test) [本地](file:///tmp/test)\n\n![远程](https://example.test/img.png) "
        "![本地图片](file:///tmp/image.png)\n\n<b>HTML</b>\n\n```cpp\nreturn 7;\n// 中文\n```");
    QWidget parent;
    bot_commands suggestions(parent);
    QString completion;
    QObject::connect(&suggestions, &bot_commands::completed, &parent, [&](QString text) { completion = text; });
    parent.show();
    suggestions.suggest("/s", true, false, {});
    assert(!suggestions.isHidden() && !suggestions.complete());
    suggestions.suggest("/app", true, false, {});
    assert(suggestions.complete() && completion == "/approve ");
    suggestions.suggest("@agent /app", false, false, {"agent"});
    assert(suggestions.isHidden() && !suggestions.complete());
    suggestions.suggest("@agent /sta", false, false, {"agent"});
    assert(suggestions.complete() && completion == "@agent /status ");
    suggestions.suggest("/sta", false, false, {});
    assert(suggestions.isHidden() && !suggestions.complete());
    parent.hide();
    assert(task_command("chat-action:/approve/123") == "/approve 123");
    assert(task_command("chat-action:/reject/42") == "/reject 42");
    assert(task_command("chat-action:/approve").isEmpty());
    assert(task_command("chat-action:/pause/123") == "/pause 123");
    assert(task_command("chat-action:/resume/123") == "/resume 123");
    assert(task_command("chat-action:/merge/123") == "/merge 123");
    assert(task_command("chat-action:/merge").isEmpty());
    assert(task_command("chat-action:/pause").isEmpty());
    assert(task_command("chat-action:/resume").isEmpty());
    assert(task_command("chat-action:/reject/0").isEmpty());
    assert(task_command("chat-action:/status") == "/status");
    assert(task_command("chat-action:/retry/42") == "/retry 42");
    for (auto const* invalid : {"chat-action:/cancel/0", "chat-action:/cancel/-1", "chat-action:/run", "chat-action:/cancel/1?next=2",
                                "chat-action:/cancel/%31", "chat-action:/cancel/9223372036854775808", "chat-action:/retry/1\n"})
    {
        assert(task_command(invalid).isEmpty());
    }
    message_markdown actions(QStringLiteral("[取消](chat-action:/cancel/42)\n\n说明 [行内](chat-action:/status)\n\n[无效](chat-action:/run)"),
                             view->font(), 240, {});
    assert(actions.begin().begin().fragment().charFormat().anchorHref() == QStringLiteral("chat-action:/cancel/42"));
    assert(!actions.lastBlock().begin().fragment().charFormat().isAnchor());
    for (auto i = actions.begin().next().begin(); !i.atEnd(); ++i)
    {
        assert(!i.fragment().charFormat().isAnchor());
    }
    message_markdown doc(md, view->font(), 240, {});
    assert(doc.toPlainText().contains("粗体") && doc.toPlainText().contains("<b>HTML</b>"));
    bool bold = false, code = false, link = false;
    for (auto block = doc.begin(); block.isValid(); block = block.next())
    {
        if (block.text() == "return 7;")
        {
            auto rect = doc.documentLayout()->blockBoundingRect(block);
            assert(doc.code_at(rect.topLeft() + QPointF(3, 5)).text == QStringLiteral("return 7;\n// 中文"));
            code = true;
        }
        for (auto it = block.begin(); !it.atEnd(); ++it)
        {
            auto f = it.fragment();
            assert(!f.charFormat().isImageFormat());
            if (f.text() == "粗体")
            {
                bold = f.charFormat().fontWeight() > QFont::Normal;
            }
            if (f.text() == QStringLiteral("复制代码"))
            {
                assert(f.charFormat().isAnchor() && doc.code_for_link(QUrl(f.charFormat().anchorHref())).text == QStringLiteral("return 7;\n// 中文"));
            }
            else if (f.charFormat().isAnchor())
            {
                assert(f.charFormat().anchorHref() == "https://example.test");
                link = true;
            }
        }
    }
    assert(bold && code && link);
    auto const fences = QStringLiteral("```cpp\nline 1\nline 2\n```\n\n```cpp\nnext block\n```");
    message_markdown adjacent(fences, view->font(), 240, {});
    for (auto b = adjacent.begin(); b.isValid(); b = b.next())
    {
        if (b.text() == "line 2" || b.text() == "next block")
        {
            auto point = adjacent.documentLayout()->blockBoundingRect(b).topLeft() + QPointF(3, 5);
            assert(adjacent.code_at(point).text == (b.text() == "line 2" ? QStringLiteral("line 1\nline 2") : QStringLiteral("next block")));
        }
    }
    for (auto theme : {chat_appearance::kLight, chat_appearance::kDark})
    {
        theme_manager::instance().set_appearance(theme);
        chat::poll_summary poll{1, false, {{1, 0, "A"}, {2, 0, "B"}}};
        int const width = 270;
        auto draw = [&]
        {
            auto const height = layout_poll_card(nullptr, view->font(), width, QStringLiteral("投票问题"), poll);
            QImage image(width, height, QImage::Format_RGB32);
            image.fill(themed("bubble_in"));
            QPainter painter(&image);
            assert(layout_poll_card(&painter, view->font(), width, QStringLiteral("投票问题"), poll) == height);
            painter.end();
            return image;
        };
        auto ballot = draw();
        poll.closed = true;
        auto zero = draw();
        assert(ballot.height() != zero.height());
        poll.options[0].votes = 1;
        poll.participants = 1;
        auto voted = draw();
        assert(voted.size() == zero.size());
        auto check_bars = [&](QList<int> votes, int participants, QList<int> percentages, bool multiple = false)
        {
            poll.participants = participants;
            poll.multiple = multiple;
            poll.options.clear();
            for (int i = 0; i < votes.size(); ++i)
            {
                poll.options.push_back({i + 1, votes[i], "选项"});
            }
            assert(poll_percentages(poll) == percentages);
            auto image = draw();
            QFont percent_font(view->font());
            percent_font.setWeight(QFont::DemiBold);
            const int left = QFontMetrics(percent_font).horizontalAdvance(QStringLiteral("100%")) + 12;
            QList<int> widths;
            int longest = 0;
            for (int y = 0; y < image.height(); ++y)
            {
                int length = 0;
                for (int x = left; x < width; ++x)
                {
                    length += image.pixelColor(x, y) == themed("accent");
                }
                if (length > 0)
                {
                    longest = std::max(longest, length);
                }
                else if (longest > 0)
                {
                    widths.append(std::exchange(longest, 0));
                }
            }
            assert(widths.size() == percentages.size());
            for (int i = 0; i < widths.size(); ++i)
            {
                const int expected = qRound(4 + (width - left - 8) * percentages[i] / 100.);
                assert(std::abs(widths[i] - expected) <= 1);
            }
        };
        check_bars({1, 0, 1, 0}, 2, {50, 0, 50, 0});
        check_bars({4, 7, 3, 4}, 18, {22, 39, 17, 22});
        check_bars({1, 0, 0}, 1, {100, 0, 0});
        check_bars({1, 1, 1}, 3, {33, 33, 33});
        check_bars({4, 2, 2}, 4, {100, 50, 50}, true);
        check_bars({0, 0}, 0, {0, 0});
        for (int i = 3; i <= 10; ++i)
        {
            poll.options.push_back({i, 0, QString(80, QChar(0x754c)).toStdString()});
        }
        assert(draw().height() > 3 * voted.height());
    }
    message_markdown quotation(
        QStringLiteral("前言\n\n> 引用\n>\n> > 深层 `code`\n> >\n> > ~~~cpp\n> > int x;\n> > ~~~\n\n结尾"), view->font(), 300, {});
    QImage guide_image(quotation.size().toSize(), QImage::Format_RGB32);
    guide_image.fill(themed("surface"));
    QPainter guides(&guide_image);
    quotation.draw_quote_guides(guides);
    guides.end();
    auto nested = quotation.find(QStringLiteral("深层")).block();
    auto outer = quotation.find(QStringLiteral("引用")).block();
    assert(nested.blockFormat().leftMargin() > outer.blockFormat().leftMargin());
    auto nested_y = qFloor(quotation.documentLayout()->blockBoundingRect(nested).center().y());
    assert(guide_image.pixelColor(2, nested_y) == themed("border_strong") &&
           guide_image.pixelColor(qRound(outer.blockFormat().leftMargin()) + 2, nested_y) == themed("border_strong"));
    assert(quotation.find(QStringLiteral("code")).charFormat().background().color() == themed("subtle"));
    message_delegate card_delegate;
    check_message_avatars(*view, card_delegate);
    check_card_actions(*view, card_delegate);
    check_code_cards(view->font());
    check_sidebar_status(chat, conversation);
    QDesktopServices::unsetUrlHandler("http");
    QDesktopServices::unsetUrlHandler("https");
    std::cout
        << "PASS Qt HTTP/HTTPS anchors, Unicode/punctuation, wrapped hit testing, both themes, system URL dispatch, clipboard and multiselect\n";
}
