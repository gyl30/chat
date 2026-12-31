#include "bot_dialog.hpp"
#include "client_bridge.hpp"
#include "theme.hpp"

#include <QCheckBox>
#include <QClipboard>
#include <QDialog>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QVBoxLayout>

void show_bot_dialog(QWidget* parent, client_bridge& client)
{
    QDialog dialog(parent);
    dialog.setObjectName(QStringLiteral("botDialog"));
    dialog.setWindowTitle(QStringLiteral("机器人"));
    auto* layout = new QVBoxLayout(&dialog);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);
    frame_dialog(dialog);
    dialog.resize(460, 490);

    auto* list = new QListWidget;
    layout->addWidget(list);
    auto* actions = new QHBoxLayout;
    auto* rotate = new QPushButton(QStringLiteral("重新生成密钥"));
    auto* revoke = new QPushButton(QStringLiteral("撤销密钥"));
    actions->addWidget(rotate);
    actions->addWidget(revoke);
    layout->addLayout(actions);

    auto* name = new QLineEdit;
    name->setPlaceholderText(QStringLiteral("机器人名称"));
    name->setMaxLength(32);
    auto* description = new QLineEdit;
    description->setPlaceholderText(QStringLiteral("描述（可选）"));
    description->setMaxLength(128);
    layout->addWidget(name);
    layout->addWidget(description);
    auto* receive = new QCheckBox(QStringLiteral("允许接收我的消息"));
    auto* upload = new QCheckBox(QStringLiteral("允许发送图片和文件"));
    for (auto* option : {receive, upload})
    {
        option->setChecked(true);
        layout->addWidget(option);
    }
    auto* create = new QPushButton(QStringLiteral("创建机器人"));
    layout->addWidget(create);
    auto* status = new QLabel;
    status->setTextFormat(Qt::PlainText);
    status->setWordWrap(true);
    layout->addWidget(status);
    auto* copy = new QPushButton(QStringLiteral("复制密钥并隐藏"));
    copy->hide();
    layout->addWidget(copy);

    quint64 request = client.list_bots();
    QString token;
    auto update = [&]
    {
        bool const idle = !request && token.isEmpty();
        auto* item = list->currentItem();
        rotate->setEnabled(idle && item);
        revoke->setEnabled(idle && item && item->data(Qt::UserRole + 1).toBool());
        create->setEnabled(idle && !name->text().trimmed().isEmpty());
        copy->setVisible(!token.isEmpty());
    };
    QObject handlers;
    QObject::connect(list, &QListWidget::currentRowChanged, &handlers, update);
    QObject::connect(name, &QLineEdit::textChanged, &handlers, update);
    QObject::connect(
        create,
        &QPushButton::clicked,
        &handlers,
        [&]
        {
            request = client.create_bot(
                name->text().trimmed(), description->text().trimmed(), receive->isChecked(), upload->isChecked());
            update();
        });
    auto change = [&](bool replace)
    {
        auto const id = list->currentItem()->data(Qt::UserRole).toLongLong();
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
            list->clear();
            for (auto const& bot : bots)
            {
                auto const state = bot.active ? QStringLiteral("已启用") : QStringLiteral("已撤销");
                auto* item = new QListWidgetItem(
                    QStringLiteral("%1  ·  #%2  ·  %3").arg(from_utf8(bot.name)).arg(bot.id).arg(state), list);
                item->setData(Qt::UserRole, static_cast<qint64>(bot.id));
                item->setData(Qt::UserRole + 1, bot.active);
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
}
