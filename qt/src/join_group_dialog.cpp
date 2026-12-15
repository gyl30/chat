#include "join_group_dialog.hpp"

#include <QDialog>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QStyle>
#include <QVBoxLayout>

#include <chat/invite.hpp>

#include "dialog_intro.hpp"
#include "theme.hpp"

std::optional<QString> ask_invite_token(QWidget* parent)
{
    QDialog dialog(parent);
    dialog.setObjectName(QStringLiteral("joinGroupDialog"));
    dialog.setWindowTitle(QStringLiteral("加入群聊"));
    auto* layout = new QVBoxLayout(&dialog);
    frame_dialog(dialog, false);
    layout->setContentsMargins(chat_theme::kDialogPadding, 0, chat_theme::kDialogPadding, chat_theme::kDialogPadding);
    layout->setSpacing(chat_theme::kDialogSpacing);
    auto* intro = new dialog_intro(u"link", QStringLiteral("用邀请码加入群聊"), QStringLiteral("邀请码由群主或管理员分享给你"), &dialog);
    layout->addWidget(intro);
    auto* input = new QLineEdit(&dialog);
    input->setObjectName(QStringLiteral("joinGroupInput"));
    input->setPlaceholderText(QStringLiteral("粘贴或输入邀请码"));
    input->setAccessibleName(QStringLiteral("邀请码"));
    input->setAlignment(Qt::AlignCenter);
    input->setMinimumWidth(chat_theme::kDialogSmallWidth - 2 * chat_theme::kDialogPadding);
    layout->addWidget(input);
    auto* problem = new QLabel(&dialog);
    problem->setObjectName(QStringLiteral("joinGroupProblem"));
    problem->setAlignment(Qt::AlignCenter);
    problem->setText(QStringLiteral(" "));
    layout->addWidget(problem);
    auto* buttons = new QHBoxLayout;
    buttons->setSpacing(chat_theme::kDialogSpacing);
    buttons->addStretch();
    auto* cancel = new QPushButton(QStringLiteral("取消"), &dialog);
    cancel->setObjectName(QStringLiteral("joinGroupCancelButton"));
    cancel->setAutoDefault(false);
    auto* join = new QPushButton(QStringLiteral("加入"), &dialog);
    join->setObjectName(QStringLiteral("joinGroupButton"));
    join->setProperty("primary", true);
    join->setDefault(true);
    join->setEnabled(false);
    buttons->addWidget(cancel);
    buttons->addWidget(join);
    layout->addLayout(buttons);
    QObject::connect(cancel, &QPushButton::clicked, &dialog, &QDialog::reject);
    QObject::connect(join, &QPushButton::clicked, &dialog, &QDialog::accept);
    QObject::connect(input,
                     &QLineEdit::textChanged,
                     &dialog,
                     [join, problem](QString const& text)
                     {
                         auto const valid = chat::normalize_invite_token(text.toStdString()).has_value();
                         join->setEnabled(valid);
                         problem->setText(!text.trimmed().isEmpty() && !valid ? QStringLiteral("邀请码格式不正确") : QStringLiteral(" "));
                     });
    input->setFocus(Qt::OtherFocusReason);
    if (dialog.exec() != QDialog::Accepted)
    {
        return std::nullopt;
    }
    return input->text();
}
