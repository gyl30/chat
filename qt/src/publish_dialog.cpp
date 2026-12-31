#include "publish_dialog.hpp"
#include "client_bridge.hpp"
#include "theme.hpp"

#include <QClipboard>
#include <QDateTime>
#include <QDialog>
#include <QGuiApplication>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QVBoxLayout>

void show_publish_dialog(QWidget* parent, client_bridge& client, qint64 conversation)
{
    QDialog dialog(parent);
    dialog.setObjectName(QStringLiteral("publishDialog"));
    dialog.setWindowTitle(QStringLiteral("频道发布 API"));
    auto* layout = new QVBoxLayout(&dialog);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);
    frame_dialog(dialog);
    dialog.resize(460, 390);
    auto* url = new QLineEdit(client.publish_url(conversation));
    url->setReadOnly(true);
    layout->addWidget(url);
    auto* copy = new QPushButton(QStringLiteral("复制发布地址"));
    layout->addWidget(copy);
    auto* keys = new QListWidget;
    keys->setObjectName(QStringLiteral("publishKeyList"));
    layout->addWidget(keys);
    auto* revoke = new QPushButton(QStringLiteral("撤销所选密钥"));
    revoke->setObjectName(QStringLiteral("revokePublishKey"));
    layout->addWidget(revoke);
    auto* name = new QLineEdit;
    name->setObjectName(QStringLiteral("publishKeyName"));
    name->setPlaceholderText(QStringLiteral("密钥名称"));
    layout->addWidget(name);
    auto* create = new QPushButton(QStringLiteral("创建密钥"));
    create->setObjectName(QStringLiteral("createPublishKey"));
    layout->addWidget(create);
    auto* status = new QLabel;
    status->setTextFormat(Qt::PlainText);
    status->setWordWrap(true);
    layout->addWidget(status);
    auto* secret = new QLineEdit;
    secret->setReadOnly(true);
    secret->hide();
    layout->addWidget(secret);
    auto* save = new QPushButton(QStringLiteral("复制密钥并隐藏"));
    save->setObjectName(QStringLiteral("copyPublishKey"));
    save->hide();
    layout->addWidget(save);
    quint64 request = client.list_publish_keys(conversation);
    auto update = [&] {
        bool const idle = !request && secret->text().isEmpty();
        revoke->setEnabled(idle && keys->currentItem());
        create->setEnabled(idle && !name->text().trimmed().isEmpty() && name->text().trimmed().toUtf8().size() <= 128);
    };
    QObject handlers;
    QObject::connect(copy, &QPushButton::clicked, &handlers, [&] { QGuiApplication::clipboard()->setText(url->text()); });
    QObject::connect(save, &QPushButton::clicked, &handlers, [&] {
        QGuiApplication::clipboard()->setText(secret->text());
        secret->clear();
        secret->hide();
        save->hide();
        status->setText(QStringLiteral("密钥已复制，请妥善保存"));
        update();
    });
    QObject::connect(name, &QLineEdit::textChanged, &handlers, update);
    QObject::connect(keys, &QListWidget::currentRowChanged, &handlers, update);
    QObject::connect(create, &QPushButton::clicked, &handlers, [&] {
        request = client.create_publish_key(conversation, name->text().trimmed());
        update();
    });
    QObject::connect(revoke, &QPushButton::clicked, &handlers, [&] {
        auto const id = keys->currentItem()->data(Qt::UserRole).toLongLong();
        if (confirm_action(&dialog, QStringLiteral("撤销密钥"), QStringLiteral("使用该密钥的程序将无法继续发布。"), QStringLiteral("撤销")))
        {
            request = client.revoke_publish_key(conversation, id);
            update();
        }
    });
    QObject::connect(
        &client, &client_bridge::publish_keys_received, &handlers, [&](quint64 number, chat::publish_keys const& result, QString const& error) {
            if (number != request)
                return;
            request = 0;
            if (!error.isEmpty())
                status->setText(error);
            keys->clear();
            for (auto const& item : result.keys)
            {
                auto const when = item.last_used_at
                                      ? QDateTime::fromMSecsSinceEpoch(item.last_used_at).toString(QStringLiteral("yyyy-MM-dd HH:mm"))
                                      : QStringLiteral("尚未使用");
                auto* row = new QListWidgetItem(from_utf8(item.name) + QStringLiteral(" · ") + when, keys);
                row->setData(Qt::UserRole, static_cast<qint64>(item.key_id));
            }
            update();
        });
    QObject::connect(&client, &client_bridge::publish_key_changed, &handlers, [&](quint64 number, QString const& token, QString const& error) {
        if (number != request)
            return;
        request = 0;
        status->setText(error);
        if (error.isEmpty())
        {
            if (!token.isEmpty())
            {
                name->clear();
                status->setText(QStringLiteral("密钥仅显示一次，请立即保存。"));
                secret->setText(token);
                secret->show();
                save->show();
            }
            request = client.list_publish_keys(conversation);
        }
        update();
    });
    QObject::connect(&client, &client_bridge::disconnected, &dialog, &QDialog::reject);
    update();
    dialog.exec();
}
