#include "edit_message_dialog.hpp"

#include <QDialogButtonBox>
#include <QLabel>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QVBoxLayout>

#include "popup_layer.hpp"
#include "emoji_text.hpp"
#include "message_model.hpp"
#include "theme.hpp"

edit_message_dialog::edit_message_dialog(QPersistentModelIndex target,
                                         std::function<QString()> unavailable_reason,
                                         std::function<QString()> send_blocker,
                                         QWidget* parent)
    : QDialog(parent),
      target_(std::move(target)),
      unavailable_reason_(std::move(unavailable_reason)),
      send_blocker_(std::move(send_blocker)),
      original_text_(target_.data(message_model::kTextRole).toString()),
      original_edited_at_(target_.data(message_model::kEditedAtRole).toLongLong())
{
    setObjectName(QStringLiteral("editMessageDialog"));
    setWindowTitle(QStringLiteral("编辑消息"));
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);

    auto* label = new QLabel(QStringLiteral("消息内容"), this);
    layout->addWidget(label);
    editor_ = new QPlainTextEdit(original_text_, this);
    editor_->setObjectName(QStringLiteral("editMessageText"));
    editor_->setAccessibleName(label->text());
    editor_->setMinimumWidth(chat_theme::metrics().dialog.narrow_width - 2 * chat_theme::metrics().dialog.padding);
    editor_->setMinimumHeight(chat_theme::metrics().compose.edit_min_height);
    editor_->setTabChangesFocus(true);
    new emoji_highlighter(editor_);
    layout->addWidget(editor_);

    status_ = new QLabel(this);
    status_->setObjectName(QStringLiteral("editMessageStatus"));
    status_->setWordWrap(true);
    status_->hide();
    layout->addWidget(status_);
    auto* buttons = new QDialogButtonBox(QDialogButtonBox::Save | QDialogButtonBox::Close, this);
    save_ = buttons->button(QDialogButtonBox::Save);
    save_->setText(QStringLiteral("保存"));
    save_->setObjectName(QStringLiteral("editMessageButton"));
    save_->setProperty("primary", true);
    save_->setDefault(true);
    buttons->button(QDialogButtonBox::Close)->setText(QStringLiteral("关闭"));
    for (auto* button : buttons->buttons())
    {
        button->setIcon({});
    }
    layout->addWidget(buttons);
    frame_dialog(*this);
    editor_->setFocus();

    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    connect(buttons, &QDialogButtonBox::accepted, this, &edit_message_dialog::submit);
}

void edit_message_dialog::refresh() { target_available(); }

bool edit_message_dialog::target_available()
{
    auto reason = unavailable_reason_();
    if (reason.isEmpty() && !target_.isValid())
    {
        reason = QStringLiteral("此消息已不在当前可访问的会话中，无法保存。");
    }
    else if (reason.isEmpty() && target_.data(message_model::kDeletedRole).toBool())
    {
        reason = QStringLiteral("此消息已撤回，无法保存。");
    }
    status_->setText(reason);
    status_->setVisible(!reason.isEmpty());
    save_->setEnabled(reason.isEmpty());
    if (!reason.isEmpty())
    {
        for (auto* confirmation : owned_dialogs(*this))
        {
            if (confirmation->objectName() == QStringLiteral("confirmationDialog"))
            {
                confirmation->reject();
            }
        }
    }
    return reason.isEmpty();
}

bool edit_message_dialog::can_save()
{
    if (!target_available())
    {
        return false;
    }
    if (auto const blocker = send_blocker_(); !blocker.isEmpty())
    {
        status_->setText(blocker);
        status_->show();
        return false;
    }
    return true;
}

void edit_message_dialog::submit()
{
    auto text = editor_->toPlainText();
    if (text == original_text_ && target_available())
    {
        accept();
        return;
    }
    if (!can_save())
    {
        return;
    }
    if (text.isEmpty())
    {
        status_->setText(QStringLiteral("消息内容不能为空。"));
        status_->show();
        return;
    }
    if ((target_.data(message_model::kTextRole).toString() != original_text_ ||
         target_.data(message_model::kEditedAtRole).toLongLong() != original_edited_at_) &&
        !confirm_action(this,
                        QStringLiteral("确认覆盖消息"),
                        QStringLiteral("此消息已在其他设备上修改。继续保存将覆盖最新内容。"),
                        QStringLiteral("继续保存"),
                        QStringLiteral("返回编辑")))
    {
        return;
    }
    if (can_save())
    {
        accept();
        emit saved(std::move(text));
    }
}
