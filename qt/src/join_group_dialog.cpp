#include "join_group_dialog.hpp"

#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QVBoxLayout>

#include <chat/invite.hpp>

#include "dialog_intro.hpp"
#include "theme.hpp"

join_group_dialog::join_group_dialog(QWidget* parent) : QDialog(parent)
{
    setObjectName(QStringLiteral("joinGroupDialog"));
    setWindowTitle(QStringLiteral("加入群聊"));
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this, false);
    layout->setContentsMargins(chat_theme::metrics().dialog.padding, 0, chat_theme::metrics().dialog.padding, chat_theme::metrics().dialog.padding);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);
    layout->addWidget(new dialog_intro(u"link", QStringLiteral("用邀请码加入群聊"), QStringLiteral("邀请码由群主或管理员分享给你"), this));
    input_ = new QLineEdit(this);
    input_->setObjectName(QStringLiteral("joinGroupInput"));
    input_->setPlaceholderText(QStringLiteral("粘贴或输入邀请码"));
    input_->setAccessibleName(QStringLiteral("邀请码"));
    input_->setAlignment(Qt::AlignCenter);
    input_->setMinimumWidth(chat_theme::metrics().dialog.narrow_width - 2 * chat_theme::metrics().dialog.padding);
    layout->addWidget(input_);
    problem_ = new QLabel(QStringLiteral(" "), this);
    problem_->setObjectName(QStringLiteral("joinGroupProblem"));
    problem_->setAlignment(Qt::AlignCenter);
    layout->addWidget(problem_);
    auto* buttons = new QHBoxLayout;
    buttons->setSpacing(chat_theme::metrics().dialog.spacing);
    buttons->addStretch();
    auto* cancel = new QPushButton(QStringLiteral("取消"), this);
    cancel->setObjectName(QStringLiteral("joinGroupCancelButton"));
    cancel->setAutoDefault(false);
    join_ = new QPushButton(QStringLiteral("加入"), this);
    join_->setObjectName(QStringLiteral("joinGroupButton"));
    join_->setProperty("primary", true);
    join_->setDefault(true);
    join_->setEnabled(false);
    buttons->addWidget(cancel);
    buttons->addWidget(join_);
    layout->addLayout(buttons);
    connect(cancel, &QPushButton::clicked, this, &QDialog::reject);
    connect(join_, &QPushButton::clicked, this, &join_group_dialog::submit);
    connect(input_,
            &QLineEdit::textChanged,
            this,
            [this](QString const& text)
            {
                problem_->setText(QStringLiteral(" "));
                join_->setEnabled(!pending_ && !text.trimmed().isEmpty());
            });
    input_->setFocus(Qt::OtherFocusReason);
}

void join_group_dialog::finish(QString const& error)
{
    if (!pending_)
    {
        return;
    }
    if (error.isEmpty())
    {
        accept();
        return;
    }
    set_pending(false);
    problem_->setText(error);
    input_->setFocus(Qt::OtherFocusReason);
    input_->selectAll();
}

void join_group_dialog::submit()
{
    if (pending_ || input_->text().trimmed().isEmpty())
    {
        return;
    }
    auto const token = chat::normalize_invite_token(input_->text().toStdString());
    if (!token)
    {
        problem_->setText(QStringLiteral("无效的邀请码"));
        input_->selectAll();
        return;
    }
    set_pending(true);
    problem_->setText(QStringLiteral(" "));
    emit join_requested(QString::fromStdString(*token));
}

void join_group_dialog::set_pending(bool pending)
{
    pending_ = pending;
    input_->setReadOnly(pending);
    join_->setEnabled(!pending && !input_->text().trimmed().isEmpty());
    join_->setText(pending ? QStringLiteral("正在加入…") : QStringLiteral("加入"));
}
