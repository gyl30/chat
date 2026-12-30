#include "login_page.hpp"

#include <QAction>
#include <QCoreApplication>
#include <QFrame>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QPushButton>
#include <QSettings>
#include <QStyle>
#include <QToolButton>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "emoji_text.hpp"
#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

void login_page::dock_server_settings()
{
    server_settings_->setFixedSize(chat_theme::metrics().auth.server_button, chat_theme::metrics().auth.server_button);
    card_layout_->insertWidget(card_layout_->indexOf(server_edit_), server_settings_, 0, Qt::AlignHCenter);
}

login_page::login_page(QString server_url, QWidget* parent) : QWidget(parent)
{
    setObjectName(QStringLiteral("loginPage"));
    auto* outer = new QVBoxLayout(this);
    outer->setContentsMargins(0, 0, 0, 0);

    auto* card = new QFrame(this);
    card->setObjectName(QStringLiteral("loginCard"));
    card->setFixedWidth(chat_theme::metrics().auth_card_width());
    auto* layout = new QVBoxLayout(card);
    card_layout_ = layout;
    layout->setContentsMargins(chat_theme::metrics().auth.padding, 8, chat_theme::metrics().auth.padding, 20);
    layout->setSpacing(chat_theme::metrics().auth.spacing);

    server_settings_ = new QToolButton(this);
    server_settings_->setObjectName(QStringLiteral("serverSettingsButton"));
    server_settings_->setIcon(svg_icon(u"settings", themed("text_secondary")));
    server_settings_->setAccessibleName(QStringLiteral("服务器设置"));
    server_settings_->setToolTip(QStringLiteral("服务器设置"));
    server_settings_->setToolButtonStyle(Qt::ToolButtonIconOnly);
    server_settings_->setCheckable(true);
    layout->addStretch(2);

    avatar_ = new QLabel(card);
    avatar_->setObjectName(QStringLiteral("loginAvatar"));
    avatar_->setFixedSize(chat_theme::metrics().auth.avatar, chat_theme::metrics().auth.avatar);
    avatar_->setAlignment(Qt::AlignCenter);
    layout->addWidget(avatar_, 0, Qt::AlignHCenter);
    layout->addSpacing(chat_theme::metrics().auth.avatar_gap);

    if (server_url.isEmpty())
    {
        if (!QCoreApplication::organizationName().isEmpty())
        {
            server_url = QSettings().value(QStringLiteral("login/last_server_url")).toString().trimmed();
        }
        if (server_url.isEmpty())
        {
            server_url = QStringLiteral("ws://100.90.77.1:18080/ws");
        }
    }
    server_edit_ = new QLineEdit(std::move(server_url), card);
    server_edit_->setObjectName(QStringLiteral("serverUrlEdit"));
    server_edit_->setAccessibleName(QStringLiteral("服务器地址"));
    server_edit_->setPlaceholderText(QStringLiteral("ws://服务器地址:端口/ws"));
    username_edit_ = new QLineEdit(card);
    username_edit_->setObjectName(QStringLiteral("loginUsernameEdit"));
    username_edit_->setAccessibleName(QStringLiteral("用户名"));
    username_edit_->setPlaceholderText(QStringLiteral("用户名"));
    username_edit_->setAlignment(Qt::AlignCenter);
    password_edit_ = new QLineEdit(card);
    password_edit_->setObjectName(QStringLiteral("loginPasswordEdit"));
    password_edit_->setAccessibleName(QStringLiteral("密码"));
    password_edit_->setPlaceholderText(QStringLiteral("密码（留空可恢复已保存的登录）"));
    password_edit_->setEchoMode(QLineEdit::Password);
    password_edit_->setAlignment(Qt::AlignCenter);
    recent_accounts_action_ =
        username_edit_->addAction(svg_icon(u"chevron-down", themed("text_secondary"), QSize(18, 18)), QLineEdit::TrailingPosition);
    recent_accounts_action_->setText(QStringLiteral("选择最近账号"));
    recent_accounts_action_->setToolTip(QStringLiteral("选择最近账号"));
    connect(recent_accounts_action_, &QAction::triggered, this, &login_page::choose_recent_account);
    layout->addWidget(username_edit_);
    layout->addWidget(password_edit_);

    status_ = new feedback_label(card);
    status_->setObjectName(QStringLiteral("subtleText"));
    status_->setAlignment(Qt::AlignCenter);
    status_->setWordWrap(true);
    layout->addWidget(status_);

    login_button_ = new QPushButton(QStringLiteral("登录"), card);
    login_button_->setObjectName(QStringLiteral("loginButton"));
    login_button_->setProperty("primary", true);
    login_button_->setDefault(true);
    layout->addWidget(login_button_);
    register_button_ = new QPushButton(QStringLiteral("注册账号"), card);
    register_button_->setObjectName(QStringLiteral("registerButton"));
    layout->addWidget(register_button_, 0, Qt::AlignHCenter);

    layout->addWidget(server_edit_);
    layout->addStretch(3);
    server_edit_->hide();
    connect(server_settings_,
            &QToolButton::toggled,
            this,
            [this](bool expanded)
            {
                server_edit_->setVisible(expanded);
                (expanded ? server_edit_ : username_edit_)->setFocus();
            });
    connect(username_edit_, &QLineEdit::textChanged, this, &login_page::update_identity);
    connect(login_button_, &QPushButton::clicked, this, &login_page::login_requested);
    connect(password_edit_, &QLineEdit::returnPressed, this, &login_page::login_requested);
    connect(register_button_, &QPushButton::clicked, this, &login_page::registration_requested);
    setTabOrder(username_edit_, password_edit_);
    setTabOrder(password_edit_, login_button_);
    setTabOrder(login_button_, register_button_);
    setTabOrder(register_button_, server_settings_);
    setTabOrder(server_settings_, server_edit_);

    outer->addWidget(card, 1, Qt::AlignHCenter);

    if (auto const accounts = recent_accounts(); !accounts.isEmpty())
    {
        username_edit_->setText(accounts.front());
    }
    update_identity();
}

QString login_page::server() const { return server_edit_->text().trimmed(); }

QString login_page::username() const { return username_edit_->text(); }

QString login_page::password() const { return password_edit_->text(); }

void login_page::set_username(QString const& username) { username_edit_->setText(username); }

void login_page::clear_password() { password_edit_->clear(); }

void login_page::set_server_enabled(bool enabled) { server_edit_->setEnabled(enabled); }

void login_page::set_busy(bool busy, bool server_locked)
{
    username_edit_->setEnabled(!busy);
    password_edit_->setEnabled(!busy);
    login_button_->setEnabled(!busy);
    login_button_->setText(busy ? QStringLiteral("请稍候…") : QStringLiteral("登录"));
    register_button_->setEnabled(!busy);
    server_edit_->setEnabled(!busy && !server_locked);
}

void login_page::set_status(QString const& text) { status_->show_status(text); }

void login_page::show_error(QString message) { status_->show_error(std::move(message)); }

void login_page::remember(QString const& username, QString const& server)
{
    if (QCoreApplication::organizationName().isEmpty() || username.isEmpty())
    {
        return;
    }
    auto accounts = recent_accounts();
    accounts.removeAll(username);
    accounts.prepend(username);
    constexpr int kMaxRecentAccounts = 5;
    QSettings settings;
    settings.setValue(QStringLiteral("login/recent_accounts"), accounts.mid(0, kMaxRecentAccounts));
    settings.setValue(QStringLiteral("login/last_server_url"), server);
    update_identity();
}

void login_page::apply_input_font()
{
    username_edit_->ensurePolished();
    username_edit_->setFont(emoji_input_font(username_edit_->font()));
}

void login_page::focus_input() { (username_edit_->text().isEmpty() ? username_edit_ : password_edit_)->setFocus(); }

void login_page::refresh_theme()
{
    server_settings_->setIcon(svg_icon(u"settings", themed("text_secondary")));
    recent_accounts_action_->setIcon(svg_icon(u"chevron-down", themed("text_secondary"), QSize(18, 18)));
    update_identity();
}

QStringList login_page::recent_accounts()
{
    if (QCoreApplication::organizationName().isEmpty())
    {
        return {};
    }
    return QSettings().value(QStringLiteral("login/recent_accounts")).toStringList();
}

void login_page::update_identity()
{
    auto const username = username_edit_->text();
    auto const size = chat_theme::metrics().auth.avatar;
    avatar_->setPixmap(username.isEmpty() ? svg_icon(u"chat", themed("on_accent"), QSize(size / 2, size / 2)).pixmap(size / 2, size / 2)
                                          : avatar_icon(username, size).pixmap(size, size));
    avatar_->setProperty("empty", username.isEmpty());
    avatar_->style()->unpolish(avatar_);
    avatar_->style()->polish(avatar_);
    recent_accounts_action_->setVisible(!recent_accounts().isEmpty());
}

void login_page::choose_recent_account()
{
    QMenu menu(username_edit_);
    menu.setObjectName(QStringLiteral("recentAccountsMenu"));
    for (auto const& account : recent_accounts())
    {
        menu.addAction(avatar_icon(account, 24),
                       account,
                       this,
                       [this, account]
                       {
                           username_edit_->setText(account);
                           password_edit_->clear();
                           password_edit_->setFocus();
                       });
    }
    menu.setMinimumWidth(username_edit_->width());
    menu.exec(username_edit_->mapToGlobal(QPoint(0, username_edit_->height())));
}
