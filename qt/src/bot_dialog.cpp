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
#include <QVBoxLayout>

namespace
{
using location = std::pair<qint64, qint64>;

location show_inbox(QWidget* parent, client_bridge& client)
{
    QDialog dialog(parent);
    auto* layout = new QVBoxLayout(&dialog);
    dialog.setWindowTitle(QStringLiteral("Agent 收件箱"));
    frame_dialog(dialog);
    dialog.resize(460, 560);
    auto* status = new QLabel;
    status->setTextFormat(Qt::PlainText);
    auto* rows = new QListWidget;
    auto* refresh = new QPushButton(QStringLiteral("刷新"));
    layout->addWidget(status);
    layout->addWidget(rows);
    layout->addWidget(refresh);
    QFile phases(QStringLiteral(":/chat/agent_phases.tsv"));
    QList<QByteArray> labels;
    if (phases.open(QIODevice::ReadOnly))
        labels = phases.readAll().trimmed().split('\n');
    location selected{};
    quint64 request = 0;
    QObject handlers;
    auto load = [&] {
        refresh->setEnabled(false);
        status->setText(QStringLiteral("正在加载…"));
        rows->clear();
        request = client.agent_inbox();
    };
    QObject::connect(refresh, &QPushButton::clicked, &handlers, load);
    QObject::connect(&client, &client_bridge::agent_inbox_received, &handlers,
                     [&](quint64 id, std::vector<chat::agent_entry> const& entries, QString const& error)
    {
        if (request != id)
            return;
        refresh->setEnabled(true);
        status->setText(!error.isEmpty() ? error : entries.empty() ? QStringLiteral("暂无上报状态的 Agent") : QStringLiteral("点击任务查看原消息"));
        for (auto const& label : labels)
        {
            auto const fields = label.split('\t');
            if (fields.size() != 2)
                continue;
            for (auto const& entry : entries)
            {
                if (entry.phase != fields[0].toStdString())
                    continue;
                auto const online = entry.online ? QStringLiteral("在线") : QStringLiteral("离线");
                auto title = QString::fromUtf8(fields[1]) + QStringLiteral(" · ") + from_utf8(entry.name) + QStringLiteral(" · ") + online;
                if (entry.task)
                    title += QStringLiteral(" · #") + QString::number(entry.task) + QStringLiteral(" · ") + from_utf8(entry.session);
                auto* item = new QListWidgetItem(title, rows);
                item->setData(Qt::UserRole, qint64(entry.conversation));
                item->setData(Qt::UserRole + 1, qint64(entry.task));
            }
        }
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
