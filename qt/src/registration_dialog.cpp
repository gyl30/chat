#include "registration_dialog.hpp"

#include <QFormLayout>
#include <QLineEdit>
#include <QPushButton>
#include <QVBoxLayout>
#include <chat/text.hpp>

#include "emoji_text.hpp"
#include "theme.hpp"

registration_dialog::registration_dialog(std::function<QString()> precondition_error, QWidget* parent)
    : QDialog(parent), precondition_error_(std::move(precondition_error))
{
    setObjectName(QStringLiteral("registrationDialog"));
    setWindowTitle(QStringLiteral("注册"));
    setModal(true);
    setFixedWidth(chat_theme::metrics().auth_card_width());
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this, false);
    layout->setContentsMargins(chat_theme::metrics().auth.padding,
                               chat_theme::metrics().auth.padding,
                               chat_theme::metrics().auth.padding,
                               chat_theme::metrics().auth.padding);
    layout->setSpacing(chat_theme::metrics().auth.spacing);

    auto* form = new QFormLayout;
    form->setRowWrapPolicy(QFormLayout::WrapAllRows);
    form->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    form->setVerticalSpacing(chat_theme::metrics().auth.form_spacing);
    username_ = new QLineEdit(this);
    password_ = new QLineEdit(this);
    confirm_ = new QLineEdit(this);
    username_->setObjectName(QStringLiteral("registrationUsernameEdit"));
    username_->setAccessibleName(QStringLiteral("用户名"));
    password_->setAccessibleName(QStringLiteral("密码"));
    confirm_->setAccessibleName(QStringLiteral("确认密码"));
    password_->setEchoMode(QLineEdit::Password);
    confirm_->setEchoMode(QLineEdit::Password);
    username_->setPlaceholderText(QStringLiteral("用户名"));
    password_->setPlaceholderText(QStringLiteral("密码"));
    confirm_->setPlaceholderText(QStringLiteral("再次输入密码"));
    form->addRow(QStringLiteral("用户名"), username_);
    form->addRow(QStringLiteral("密码"), password_);
    form->addRow(QStringLiteral("确认密码"), confirm_);
    layout->addLayout(form);

    status_ = new feedback_label(this);
    status_->setObjectName(QStringLiteral("subtleText"));
    status_->setWordWrap(true);
    layout->addWidget(status_);

    submit_button_ = new QPushButton(QStringLiteral("创建账号"), this);
    submit_button_->setObjectName(QStringLiteral("registrationSubmitButton"));
    submit_button_->setProperty("primary", true);
    submit_button_->setDefault(true);
    layout->addWidget(submit_button_);
    cancel_button_ = new QPushButton(QStringLiteral("返回登录"), this);
    cancel_button_->setObjectName(QStringLiteral("registrationCancelButton"));
    layout->addWidget(cancel_button_);
    setTabOrder(username_, password_);
    setTabOrder(password_, confirm_);
    setTabOrder(confirm_, submit_button_);
    setTabOrder(submit_button_, cancel_button_);

    connect(submit_button_, &QPushButton::clicked, this, &registration_dialog::submit);
    connect(confirm_, &QLineEdit::returnPressed, this, &registration_dialog::submit);
    connect(cancel_button_, &QPushButton::clicked, this, &QDialog::reject);
}

void registration_dialog::start()
{
    clear_fields();
    status_->clear();
    set_busy(false);
    open();
    username_->setFocus();
}

void registration_dialog::finish()
{
    set_busy(false);
    status_->clear();
    accept();
    clear_fields();
}

void registration_dialog::apply_input_font()
{
    username_->ensurePolished();
    username_->setFont(emoji_input_font(username_->font()));
}

void registration_dialog::set_busy(bool busy)
{
    username_->setEnabled(!busy);
    password_->setEnabled(!busy);
    confirm_->setEnabled(!busy);
    submit_button_->setEnabled(!busy);
    cancel_button_->setEnabled(!busy);
}

void registration_dialog::set_status(QString const& text) { status_->show_status(text); }

void registration_dialog::show_error(QString message) { status_->show_error(std::move(message)); }

void registration_dialog::clear_fields()
{
    username_->clear();
    password_->clear();
    confirm_->clear();
}

void registration_dialog::submit()
{
    if (auto const error = precondition_error_(); !error.isEmpty())
    {
        emit invalid_input(error);
        return;
    }
    auto const username = username_->text();
    auto const password = password_->text();
    if (username.isEmpty() || password.isEmpty() || confirm_->text().isEmpty())
    {
        emit invalid_input(QStringLiteral("用户名和密码不能为空"));
        return;
    }
    if (!chat::valid_username(username.toUtf8().toStdString()))
    {
        emit invalid_input(QStringLiteral("用户名须为 1–64 UTF-8 字节，首尾不能有空白，且不能含 @ 或控制字符"));
        return;
    }
    if (password != confirm_->text())
    {
        emit invalid_input(QStringLiteral("两次输入的密码不一致"));
        return;
    }
    status_->clear();
    emit submitted(username, password);
}
