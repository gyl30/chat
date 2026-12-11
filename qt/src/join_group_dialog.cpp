#include "join_group_dialog.hpp"

#include <QDialogButtonBox>
#include <QInputDialog>
#include <QLayout>
#include <QLineEdit>
#include <QPushButton>
#include <QStyle>

#include <chat/invite.hpp>

#include "theme.hpp"

std::optional<QString> ask_invite_token(QWidget* parent)
{
    QInputDialog dialog(parent);
    dialog.setObjectName(QStringLiteral("joinGroupDialog"));
    dialog.setWindowTitle(QStringLiteral("加入群聊"));
    dialog.setLabelText(QStringLiteral("邀请码"));
    dialog.setInputMode(QInputDialog::TextInput);
    dialog.setOkButtonText(QStringLiteral("加入"));
    dialog.setCancelButtonText(QStringLiteral("取消"));
    dialog.layout()->setContentsMargins(
        chat_theme::kDialogPadding, chat_theme::kDialogPadding, chat_theme::kDialogPadding, chat_theme::kDialogPadding);
    dialog.layout()->setSpacing(chat_theme::kDialogSpacing);
    frame_dialog(dialog, false);
    auto* buttons = dialog.findChild<QDialogButtonBox*>();
    auto* ok = buttons->button(QDialogButtonBox::Ok);
    ok->setObjectName(QStringLiteral("joinGroupButton"));
    ok->setProperty("primary", true);
    for (auto* button : buttons->buttons())
    {
        button->setIcon({});
        button->style()->unpolish(button);
        button->style()->polish(button);
    }
    auto* input = dialog.findChild<QLineEdit*>();
    input->setMinimumWidth(chat_theme::kDialogSmallWidth - 2 * chat_theme::kDialogPadding);
    input->setAccessibleName(QStringLiteral("邀请码"));
    ok->setEnabled(false);
    QObject::connect(input,
                     &QLineEdit::textChanged,
                     &dialog,
                     [&dialog, ok](QString const& text)
                     {
                         auto const valid = chat::normalize_invite_token(text.toStdString()).has_value();
                         ok->setEnabled(valid);
                         dialog.setLabelText(!text.isEmpty() && !valid ? QStringLiteral("邀请码格式不正确，请检查后重试") : QStringLiteral("邀请码"));
                     });
    if (dialog.exec() != QDialog::Accepted)
    {
        return std::nullopt;
    }
    return dialog.textValue();
}
