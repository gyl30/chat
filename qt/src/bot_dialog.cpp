#include "bot_dialog.hpp"
#include "bot_bindings_dialog.hpp"
#include "avatar.hpp"
#include "client_bridge.hpp"
#include "theme.hpp"

#include <QCheckBox>
#include <QClipboard>
#include <QDialog>
#include <QFile>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QScrollBar>
#include <QTimer>
#include <QVBoxLayout>

#include <algorithm>
#include <map>
#include <tuple>

namespace
{
using location = std::pair<qint64, qint64>;

enum class presence
{
    kOnline,
    kBusy,
    kApproval,
    kOffline
};

presence agent_presence(chat::agent_entry const& entry)
{
    if (!entry.online)
        return presence::kOffline;
    if (entry.phase == "PendingApproval")
        return presence::kApproval;
    if (entry.phase == "Running" || entry.phase == "Approved" || entry.phase == "Queued")
        return presence::kBusy;
    return presence::kOnline;
}

struct inbox_task
{
    location source{};
    QStringList lines;
    int completed{};
    int priority{};
};

using phase_labels = std::map<std::string, std::pair<int, QString>>;

QString populate_inbox(QListWidget& rows, std::vector<chat::agent_entry> const& entries, phase_labels const& labels)
{
    std::map<qint64, presence> agents;
    std::map<std::tuple<qint64, qint64, qint64>, std::size_t> positions;
    std::vector<inbox_task> tasks;
    for (auto const& entry : entries)
    {
        auto& state = agents[entry.bot_id];
        state = std::max(state, agent_presence(entry));
        auto const key = std::tuple(entry.conversation, entry.task, entry.task ? 0 : entry.bot_id);
        auto const [pos, fresh] = positions.try_emplace(key, tasks.size());
        if (fresh)
            tasks.push_back({{entry.conversation, entry.task}, {}, 0, static_cast<int>(labels.size())});
        auto& task = tasks[pos->second];
        auto const label = labels.find(entry.phase);
        if (label != labels.end())
            task.priority = std::min(task.priority, label->second.first);
        auto const phase = label == labels.end() ? from_utf8(entry.phase) : label->second.second;
        auto const online = entry.online ? QStringLiteral("在线") : QStringLiteral("离线");
        auto line = phase + QStringLiteral(" · ") + from_utf8(entry.name) + QStringLiteral(" · ") + online;
        if (entry.task > 0)
            line += QStringLiteral(" · ") + from_utf8(entry.session);
        task.lines.append(line);
        if (entry.phase == "Completed")
            ++task.completed;
    }
    std::ranges::stable_sort(tasks, [](inbox_task const& a, inbox_task const& b)
    { return a.priority != b.priority ? a.priority < b.priority : a.source.second > b.source.second; });

    auto const scroll = rows.verticalScrollBar()->value();
    auto const* current = rows.currentItem();
    location const active{current ? current->data(Qt::UserRole).toLongLong() : 0, current ? current->data(Qt::UserRole + 1).toLongLong() : 0};
    rows.clear();
    for (auto const& task : tasks)
    {
        auto const [conversation, id] = task.source;
        QString title;
        if (task.lines.size() > 1)
            title = QStringLiteral("#%1 · 已完成 %2/%3\n").arg(id).arg(task.completed).arg(task.lines.size());
        else if (id > 0)
            title = QStringLiteral("#%1 · ").arg(id);
        title += task.lines.join(u'\n');
        auto* item = new QListWidgetItem(title, &rows);
        item->setData(Qt::UserRole, conversation);
        item->setData(Qt::UserRole + 1, id);
        if (id && task.source == active)
            rows.setCurrentItem(item);
    }
    rows.doItemsLayout();
    rows.verticalScrollBar()->setValue(scroll);
    if (entries.empty())
        return QStringLiteral("暂无上报状态的 Agent");
    auto const count = [&](presence state) { return std::ranges::count(agents, state, &std::pair<qint64 const, presence>::second); };
    return QStringLiteral("在线 %1 · 忙碌 %2 · 待审批 %3 · 离线 %4")
        .arg(count(presence::kOnline)).arg(count(presence::kBusy)).arg(count(presence::kApproval)).arg(count(presence::kOffline));
}

location show_inbox(QWidget* parent, client_bridge& client)
{
    QDialog dialog(parent);
    auto* layout = new QVBoxLayout(&dialog);
    dialog.setWindowTitle(QStringLiteral("Agent 收件箱"));
    frame_dialog(dialog);
    dialog.resize(460, 560);
    auto* status = new QLabel;
    status->setTextFormat(Qt::PlainText);
    status->setText(QStringLiteral("正在加载…"));
    status->setWordWrap(true);
    auto* rows = new QListWidget;
    rows->setWordWrap(true);
    rows->setSpacing(3);
    rows->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    auto* refresh = new QPushButton(QStringLiteral("刷新"));
    layout->addWidget(status);
    layout->addWidget(rows);
    layout->addWidget(refresh);
    QFile phases(QStringLiteral(":/chat/agent_phases.tsv"));
    phase_labels labels;
    if (phases.open(QIODevice::ReadOnly))
    {
        while (!phases.atEnd())
        {
            auto const fields = phases.readLine().trimmed().split('\t');
            if (fields.size() == 2)
                labels.emplace(fields[0].toStdString(), std::pair(static_cast<int>(labels.size()), QString::fromUtf8(fields[1])));
        }
    }
    location selected{};
    quint64 request = 0;
    QTimer timer;
    timer.setSingleShot(true);
    QObject handlers;
    auto load = [&] {
        timer.stop();
        refresh->setEnabled(false);
        request = client.agent_inbox();
    };
    QObject::connect(&timer, &QTimer::timeout, &handlers, load);
    QObject::connect(refresh, &QPushButton::clicked, &handlers, load);
    QObject::connect(&client, &client_bridge::agent_inbox_received, &handlers,
                     [&](quint64 id, std::vector<chat::agent_entry> const& entries, QString const& error)
    {
        if (request != id)
            return;
        refresh->setEnabled(true);
        if (error.isEmpty())
            status->setText(populate_inbox(*rows, entries, labels));
        else
        {
            rows->clear();
            status->setText(error);
        }
        timer.start(10000);
    });
    auto open = [&](QListWidgetItem* item) {
        auto const task = item->data(Qt::UserRole + 1).toLongLong();
        if (task > 0)
        {
            selected = {item->data(Qt::UserRole).toLongLong(), task};
            dialog.accept();
        }
    };
    QObject::connect(rows, &QListWidget::itemClicked, &handlers, open);
    QObject::connect(rows, &QListWidget::itemActivated, &handlers, open);
    QObject::connect(&client, &client_bridge::disconnected, &dialog, &QDialog::reject);
    load();
    dialog.exec();
    return selected;
}
}

std::pair<qint64, qint64> show_bot_dialog(QWidget* parent, client_bridge& client)
{
    QDialog dialog(parent);
    dialog.setObjectName(QStringLiteral("botDialog"));
    dialog.setWindowTitle(QStringLiteral("机器人"));
    auto* layout = new QVBoxLayout(&dialog);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);
    frame_dialog(dialog);
    dialog.resize(460, 560);

    location selected{};
    auto* inbox = new QPushButton(QStringLiteral("Agent 收件箱"));
    layout->addWidget(inbox);
    auto* list = new QListWidget;
    layout->addWidget(list);
    auto* actions = new QHBoxLayout;
    auto* rotate = new QPushButton(QStringLiteral("重新生成密钥"));
    auto* revoke = new QPushButton(QStringLiteral("撤销密钥"));
    actions->addWidget(rotate);
    auto* remove = new QPushButton(QStringLiteral("删除机器人"));
    actions->addWidget(revoke);
    actions->addWidget(remove);
    layout->addLayout(actions);

    auto* details = new QHBoxLayout;
    auto* avatar = new QPushButton(QStringLiteral("更换头像"));
    auto* clear = new QPushButton(QStringLiteral("清除头像"));
    auto* bindings = new QPushButton(QStringLiteral("群组与频道"));
    for (auto* button : {avatar, clear, bindings})
        details->addWidget(button);
    layout->addLayout(details);

    auto* name = new QLineEdit;
    name->setPlaceholderText(QStringLiteral("机器人名称"));
    name->setMaxLength(32);
    auto* description = new QLineEdit;
    description->setPlaceholderText(QStringLiteral("描述（可选）"));
    description->setMaxLength(128);
    layout->addWidget(name);
    layout->addWidget(description);
    auto* receive = new QCheckBox(QStringLiteral("允许接收私聊和已授权的群消息"));
    auto* upload = new QCheckBox(QStringLiteral("允许发送图片和文件"));
    for (auto* option : {receive, upload})
    {
        option->setChecked(true);
        layout->addWidget(option);
    }
    auto* create = new QPushButton(QStringLiteral("创建机器人"));
    auto* edits = new QHBoxLayout;
    auto* add = new QPushButton(QStringLiteral("新建"));
    edits->addWidget(create);
    edits->addWidget(add);
    layout->addLayout(edits);
    auto* status = new QLabel;
    status->setTextFormat(Qt::PlainText);
    status->setWordWrap(true);
    layout->addWidget(status);
    auto* copy = new QPushButton(QStringLiteral("复制密钥并隐藏"));
    copy->hide();
    layout->addWidget(copy);

    quint64 request = client.list_bots();
    QString token;
    std::vector<chat::bot_info> records;
    auto current = [&]() -> chat::bot_info const* { return list->currentRow() < 0 ? nullptr : &records.at(list->currentRow()); };
    auto update = [&]
    {
        bool const idle = !request && token.isEmpty();
        auto const* bot = current();
        inbox->setEnabled(idle);
        list->setEnabled(idle);
        for (auto* button : {rotate, remove, avatar, clear, bindings, add})
            button->setEnabled(idle && bot);
        revoke->setEnabled(idle && bot && bot->active);
        create->setText(bot ? QStringLiteral("保存修改") : QStringLiteral("创建机器人"));
        create->setEnabled(idle && !name->text().trimmed().isEmpty());
        copy->setVisible(!token.isEmpty());
    };
    QObject handlers;
    QObject::connect(inbox, &QPushButton::clicked, &handlers, [&] {
        selected = show_inbox(&dialog, client);
        if (selected.second)
            dialog.accept();
    });
    QObject::connect(list, &QListWidget::currentRowChanged, &handlers, [&]
    {
        auto const* bot = current();
        name->setText(bot ? from_utf8(bot->name) : QString{});
        description->setText(bot ? from_utf8(bot->description) : QString{});
        receive->setChecked(!bot || bot->can_receive);
        upload->setChecked(!bot || bot->can_upload);
        update();
    });
    QObject::connect(add, &QPushButton::clicked, &handlers, [&] { list->setCurrentRow(-1); name->setFocus(); });
    QObject::connect(bindings, &QPushButton::clicked, &handlers, [&] { show_bot_bindings(&dialog, client, *current()); });
    QObject::connect(avatar, &QPushButton::clicked, &handlers, [&]
    {
        auto bytes = choose_avatar(&dialog);
        if (!bytes)
            status->setText(bytes.error());
        else if (!bytes->isEmpty())
            request = client.set_bot_avatar(current()->id, std::move(*bytes));
        update();
    });
    QObject::connect(clear, &QPushButton::clicked, &handlers, [&]
    {
        request = client.set_bot_avatar(current()->id, {});
        update();
    });
    QObject::connect(remove, &QPushButton::clicked, &handlers, [&]
    {
        if (confirm_action(&dialog, remove->text(), QStringLiteral("删除后密钥和全部授权立即失效，历史消息保留。"), remove->text()))
        {
            request = client.delete_bot(current()->id);
            update();
        }
    });
    QObject::connect(name, &QLineEdit::textChanged, &handlers, update);
    QObject::connect(
        create,
        &QPushButton::clicked,
        &handlers,
        [&]
        {
            if (auto const* bot = current())
            {
                auto edited = *bot;
                edited.name = to_utf8(name->text().trimmed());
                edited.description = to_utf8(description->text().trimmed());
                edited.can_receive = receive->isChecked();
                edited.can_upload = upload->isChecked();
                request = client.update_bot(std::move(edited));
            }
            else
                request = client.create_bot(name->text().trimmed(), description->text().trimmed(), receive->isChecked(), upload->isChecked());
            update();
        });
    auto change = [&](bool replace)
    {
        auto const id = current()->id;
        auto const title = replace ? rotate->text() : revoke->text();
        if (confirm_action(&dialog, title, QStringLiteral("原密钥将立即失效，历史消息会保留。"), title))
        {
            request = replace ? client.rotate_bot_token(id) : client.revoke_bot_token(id);
            update();
        }
    };
    QObject::connect(rotate, &QPushButton::clicked, &handlers, [&] { change(true); });
    QObject::connect(revoke, &QPushButton::clicked, &handlers, [&] { change(false); });
    QObject::connect(copy,
                     &QPushButton::clicked,
                     &handlers,
                     [&]
                     {
                         QGuiApplication::clipboard()->setText(token);
                         token.clear();
                         status->setText(QStringLiteral("密钥已复制，请妥善保存。"));
                         update();
                     });
    QObject::connect(
        &client,
        &client_bridge::bots_received,
        &handlers,
        [&](quint64 number, std::vector<chat::bot_info> const& bots, QString const& error)
        {
            if (number != request)
                return;
            request = 0;
            auto const selected = current() ? current()->id : 0;
            list->clear();
            records = bots;
            for (auto const& bot : records)
            {
                auto const state = bot.active ? QStringLiteral("已启用") : QStringLiteral("已撤销");
                auto* item = new QListWidgetItem(
                    QStringLiteral("%1  ·  #%2  ·  %3").arg(from_utf8(bot.name)).arg(bot.id).arg(state), list);
                if (bot.id == selected)
                    list->setCurrentItem(item);
            }
            if (token.isEmpty())
                status->setText(error.isEmpty() ? QStringLiteral("创建后可在聊天列表中与机器人私聊。") : error);
            update();
        });
    QObject::connect(&client,
                     &client_bridge::bot_changed,
                     &handlers,
                     [&](quint64 number, QString const& key, QString const& error)
                     {
                         if (number != request)
                             return;
                         request = 0;
                         token = key;
                         status->setText(error);
                         if (error.isEmpty())
                         {
                             if (!token.isEmpty())
                             {
                                 name->clear();
                                 description->clear();
                                 status->setText(QStringLiteral("密钥只能复制一次，关闭窗口前请保存。"));
                             }
                             request = client.list_bots();
                         }
                         update();
                     });
    QObject::connect(&client, &client_bridge::disconnected, &dialog, &QDialog::reject);
    update();
    dialog.exec();
    return selected;
}
