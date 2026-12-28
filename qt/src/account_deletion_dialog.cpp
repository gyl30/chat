#include "account_deletion_dialog.hpp"

#include <chat/text.hpp>

#include <QDialogButtonBox>
#include <QFormLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QVBoxLayout>

#include "client_bridge.hpp"
#include "theme.hpp"

account_deletion_dialog::account_deletion_dialog(client_bridge& client, QWidget* parent) : QDialog(parent), client_(client)
{
    setObjectName(QStringLiteral("accountDeletionDialog"));
    setWindowTitle(QStringLiteral("注销账号"));
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this, false);
    auto* warning = new QLabel(QStringLiteral("注销后账号将被永久删除，无法恢复：\n"
                                              "· 好友、群聊、收藏和草稿将被删除；\n"
                                              "· 你是群主的群会转让给其他成员；\n"
                                              "· 聊天记录中你发过的消息会保留，并显示为「已注销用户」。"),
                               this);
    warning->setObjectName(QStringLiteral("accountDeletionWarning"));
    warning->setTextFormat(Qt::PlainText);
    layout->addWidget(warning);
    auto* form = new QFormLayout;
    password_ = new QLineEdit(this);
    password_->setObjectName(QStringLiteral("accountDeletionPassword"));
    password_->setEchoMode(QLineEdit::Password);
    form->addRow(QStringLiteral("当前密码"), password_);
    layout->addLayout(form);
    status_ = new feedback_label(this);
    status_->setObjectName(QStringLiteral("accountDeletionStatus"));
    status_->setTextFormat(Qt::PlainText);
    status_->setWordWrap(true);
    status_->hide();
    layout->addWidget(status_);
    auto* buttons = new QDialogButtonBox(this);
    buttons->addButton(QStringLiteral("取消"), QDialogButtonBox::RejectRole)->setAutoDefault(false);
    confirm_ = buttons->addButton(QStringLiteral("永久注销"), QDialogButtonBox::AcceptRole);
    confirm_->setObjectName(QStringLiteral("confirmAccountDeletion"));
    confirm_->setProperty("dangerAction", true);
    confirm_->setAutoDefault(false);
    layout->addWidget(buttons);

    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    connect(confirm_, &QPushButton::clicked, this, &account_deletion_dialog::submit);
    connect(password_, &QLineEdit::returnPressed, this, &account_deletion_dialog::submit);
    connect(password_, &QLineEdit::textChanged, this, &account_deletion_dialog::update_actions);
    connect(&client_, &client_bridge::account_deletion_finished, this, &account_deletion_dialog::finish);
    connect(&client_, &client_bridge::disconnected, this, &QDialog::reject);
    connect(&client_, &client_bridge::login_revoked, this, &QDialog::reject);
    update_actions();
    password_->setFocus(Qt::OtherFocusReason);
}

void account_deletion_dialog::submit()
{
    if (pending_ || !confirm_->isEnabled())
    {
        return;
    }
    pending_ = true;
    status_->hide();
    update_actions();
    client_.delete_account(password_->text());
}

void account_deletion_dialog::finish(QString const& error)
{
    pending_ = false;
    if (error.isEmpty())
    {
        accept();
        return;
    }
    password_->clear();
    password_->setFocus(Qt::OtherFocusReason);
    status_->show();
    status_->show_error(error);
    update_actions();
    adjustSize();
}

void account_deletion_dialog::update_actions()
{
    password_->setEnabled(!pending_);
    confirm_->setEnabled(!pending_ && chat::valid_password(password_->text().toStdString()));
}
