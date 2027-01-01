#include "bot_bindings_dialog.hpp"
#include "theme.hpp"

#include <algorithm>
#include <QCheckBox>
#include <QDialog>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QRegularExpressionValidator>
#include <QVBoxLayout>

void show_bot_bindings(QWidget* parent, client_bridge& client, chat::bot_info const& bot)
{
    QDialog dialog(parent);
    dialog.setWindowTitle(QStringLiteral("群组与频道 · %1").arg(from_utf8(bot.name)));
    auto* layout = new QVBoxLayout(&dialog);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);
    frame_dialog(dialog);
    dialog.resize(460, 490);
    auto* list = new QListWidget;
    layout->addWidget(list);
    auto* alias = new QLineEdit;
    alias->setPlaceholderText(QStringLiteral("别名（1 至 32 位字母、数字或下划线）"));
    alias->setValidator(new QRegularExpressionValidator(QRegularExpression(QStringLiteral("[A-Za-z0-9_]{1,32}")), alias));
    layout->addWidget(alias);
    auto* receive = new QCheckBox(QStringLiteral("接收以 @别名 开头的群消息及对机器人的回复"));
    auto* send = new QCheckBox(QStringLiteral("允许发送消息"));
    auto* upload = new QCheckBox(QStringLiteral("允许发送图片和文件"));
    for (auto* option : {receive, send, upload})
        layout->addWidget(option);
    auto* actions = new QHBoxLayout;
    auto* save = new QPushButton(QStringLiteral("保存授权"));
    auto* remove = new QPushButton(QStringLiteral("撤销授权"));
    actions->addWidget(save);
    actions->addWidget(remove);
    layout->addLayout(actions);
    auto* status = new QLabel;
    status->setTextFormat(Qt::PlainText);
    status->setWordWrap(true);
    layout->addWidget(status);

    chat::bot_bindings data;
    quint64 request = client.list_bot_bindings(bot.id);
    qint64 selected = 0;
    auto lookup = [&](qint64 id) { return std::ranges::find(data.bindings, id, &chat::bot_binding::conversation); };
    auto update = [&]
    {
        list->setEnabled(!request);
        bool const ready = !request && selected;
        alias->setEnabled(ready);
        receive->setEnabled(ready && bot.can_receive);
        send->setEnabled(ready);
        upload->setEnabled(ready && bot.can_upload && send->isChecked());
        save->setEnabled(ready && alias->hasAcceptableInput());
        remove->setEnabled(ready && lookup(selected) != data.bindings.end());
    };
    QObject handlers;
    QObject::connect(list, &QListWidget::currentRowChanged, &handlers, [&](int index)
    {
        if (index < 0)
            return;
        auto const& target = data.targets.at(index);
        selected = target.conversation;
        auto const found = lookup(selected);
        bool const bound = found != data.bindings.end();
        alias->setText(bound ? from_utf8(found->alias) : QStringLiteral("bot_%1").arg(bot.id));
        receive->setVisible(!target.channel);
        receive->setChecked(!target.channel && (bound ? found->can_receive : bot.can_receive));
        send->setChecked(!bound || found->can_send);
        upload->setChecked(bound && found->can_upload);
        status->setText(target.channel ? QStringLiteral("机器人将以频道所有者身份发布，不能读取频道消息。")
                                       : QStringLiteral("仅接收授权后的新消息。机器人全局权限优先。"));
        update();
    });
    QObject::connect(alias, &QLineEdit::textChanged, &handlers, update);
    QObject::connect(send, &QCheckBox::toggled, &handlers, update);
    QObject::connect(save, &QPushButton::clicked, &handlers, [&]
    {
        request = client.set_bot_binding(bot.id, {selected, to_utf8(alias->text()), receive->isChecked(),
                                                 send->isChecked(), send->isChecked() && upload->isChecked(), 0});
        update();
    });
    QObject::connect(remove, &QPushButton::clicked, &handlers, [&]
    {
        if (confirm_action(&dialog, remove->text(), QStringLiteral("机器人将停止在此会话中收发消息。"), remove->text()))
        {
            request = client.remove_bot_binding(bot.id, selected);
            update();
        }
    });
    QObject::connect(&client, &client_bridge::bot_bindings_received, &handlers,
                     [&](quint64 number, chat::bot_bindings result, QString const& error)
    {
        if (request != number)
            return;
        request = 0;
        list->clear();
        data = std::move(result);
        int row = 0;
        for (auto const& target : data.targets)
        {
            if (selected == target.conversation)
                row = list->count();
            auto const binding = lookup(target.conversation);
            auto label = QStringLiteral("%1 · %2  #%3").arg(target.channel ? QStringLiteral("频道") : QStringLiteral("群组"),
                                                        from_utf8(target.title)).arg(target.conversation);
            if (binding != data.bindings.end())
                label += QStringLiteral("  ·  已授权 @%1").arg(from_utf8(binding->alias));
            list->addItem(label);
        }
        selected = 0;
        status->setText(error.isEmpty() ? QStringLiteral("暂无可管理的群组或频道。") : error);
        if (list->count())
            list->setCurrentRow(row);
        update();
    });
    QObject::connect(&client, &client_bridge::bot_changed, &handlers, [&](quint64 number, QString const&, QString const& error)
    {
        if (number != request)
            return;
        request = error.isEmpty() ? client.list_bot_bindings(bot.id) : 0;
        status->setText(error);
        update();
    });
    QObject::connect(&client, &client_bridge::disconnected, &dialog, &QDialog::reject);
    update();
    dialog.exec();
}
