#include "profile_controls.hpp"
#include "theme.hpp"
#include "settings_dialog.hpp"

#include "icons.hpp"
#include "theme_manager.hpp"
#include "motion.hpp"
#include "tool_tips.hpp"
#include "ui_scale.hpp"
#include <QButtonGroup>
#include <QPainter>

#include <QCheckBox>
#include <QComboBox>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QPushButton>
#include <QScrollArea>
#include <QSignalBlocker>
#include <QStackedWidget>
#include <QToolButton>
#include <QTransform>
#include <QVBoxLayout>

#include <array>
#include <utility>

namespace
{
QVBoxLayout* make_page(QStackedWidget& pages, QString name)
{
    auto* scroll = new QScrollArea(&pages);
    scroll->setObjectName(name + QStringLiteral("Scroll"));
    scroll->setWidgetResizable(true);
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto* body = new QWidget(scroll);
    body->setObjectName(name + QStringLiteral("Page"));
    auto* layout = new QVBoxLayout(body);
    layout->setContentsMargins(chat_theme::metrics().setting.page_margins);
    layout->setSpacing(chat_theme::metrics().setting.page_spacing);
    scroll->setWidget(body);
    pages.addWidget(scroll);
    return layout;
}

QLabel* hint(QVBoxLayout* layout, QString text, QString name = QStringLiteral("settingsHint"))
{
    auto* label = new QLabel(std::move(text), layout->parentWidget());
    label->setObjectName(std::move(name));
    label->setTextFormat(Qt::PlainText);
    label->setWordWrap(true);
    layout->addWidget(label);
    return label;
}

QCheckBox* checkbox(QVBoxLayout* layout, QString text, QString name)
{
    auto* option = new QCheckBox(std::move(text), layout->parentWidget());
    option->setObjectName(std::move(name));
    option->setAccessibleName(option->text());
    layout->addWidget(option);
    return option;
}

QString page_title(int page)
{
    static std::array<QString, 4> const titles = {
        QStringLiteral("设置"), QStringLiteral("通知"), QStringLiteral("外观与聊天"), QStringLiteral("桌面与窗口")};
    return titles.at(static_cast<std::size_t>(page));
}
}

settings_dialog::settings_dialog(QWidget* parent) : QDialog(parent)
{
    setObjectName(QStringLiteral("settingsDialog"));
    setWindowTitle(QStringLiteral("设置"));
    setAccessibleName(QStringLiteral("设置"));
    setWindowFlags(Qt::Dialog | Qt::FramelessWindowHint);
    setWindowModality(Qt::WindowModal);
    resize(chat_theme::metrics().dialog.medium_width, 530);
    setMinimumSize(chat_theme::metrics().setting.min_width, chat_theme::metrics().setting.min_height);

    auto* outer = new QVBoxLayout(this);
    outer->setContentsMargins(0, 0, 0, 0);
    outer->setSpacing(0);
    build_header(*outer);
    pages_ = new QStackedWidget(this);
    pages_->setObjectName(QStringLiteral("settingsPages"));
    outer->addWidget(pages_, 1);
    build_home_page();
    build_notification_page();
    build_chat_page();
    build_desktop_page();
    connect_navigation();
    dock_popup(*this);
}

void settings_dialog::build_header(QVBoxLayout& outer)
{
    auto* bar = popup_title_bar(*this);
    header_ = new QHBoxLayout(bar);
    auto* header = header_;
    back_ = new QToolButton(bar);
    back_->setObjectName(QStringLiteral("settingsBackButton"));
    back_->setAccessibleName(QStringLiteral("返回设置首页"));
    back_->setToolTip(shortcut_tool_tip(QStringLiteral("返回设置首页"), Qt::Key_Escape));
    back_->setFocusPolicy(Qt::TabFocus);
    back_->setCursor(Qt::PointingHandCursor);
    header->addWidget(back_);
    title_ = dialog_title(*this, QStringLiteral("设置"));
    title_->setParent(bar);
    title_->setObjectName(QStringLiteral("settingsTitle"));
    add_title(*header, *title_);
    close_ = new QToolButton(bar);
    close_->setObjectName(QStringLiteral("settingsCloseButton"));
    close_->setAccessibleName(QStringLiteral("关闭设置"));
    close_->setToolTip(QStringLiteral("关闭设置"));
    close_->setFocusPolicy(Qt::TabFocus);
    close_->setCursor(Qt::PointingHandCursor);
    header->addWidget(close_);
    outer.addWidget(bar);
}

void settings_dialog::build_home_page()
{
    auto* home = make_page(*pages_, QStringLiteral("settingsHome"));
    account_ = new QToolButton(home->parentWidget());
    account_->setObjectName(QStringLiteral("settingsAccountButton"));
    account_->setAccessibleName(QStringLiteral("我的账号"));
    account_->setCursor(Qt::PointingHandCursor);
    account_->setMinimumHeight(chat_theme::metrics().setting.account_min_height);
    account_->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Minimum);
    auto* identity = new QHBoxLayout(account_);
    identity->setContentsMargins(chat_theme::metrics().setting.identity_margins);
    identity->setSpacing(chat_theme::metrics().setting.identity_spacing);
    account_avatar_ = new QLabel(account_);
    account_avatar_->setObjectName(QStringLiteral("settingsAccountAvatar"));
    account_avatar_->setFixedSize(chat_theme::metrics().setting.account_avatar, chat_theme::metrics().setting.account_avatar);
    account_avatar_->setAttribute(Qt::WA_TransparentForMouseEvents);
    identity->addWidget(account_avatar_);
    auto* identity_text = new QVBoxLayout;
    identity_text->setSpacing(chat_theme::metrics().setting.identity_text_spacing);
    auto* account_caption = new QLabel(QStringLiteral("我的账号"), account_);
    account_caption->setObjectName(QStringLiteral("settingsAccountCaption"));
    account_caption->setAttribute(Qt::WA_TransparentForMouseEvents);
    account_name_ = new QLabel(account_);
    account_name_->setObjectName(QStringLiteral("settingsAccountName"));
    account_name_->setTextFormat(Qt::PlainText);
    account_name_->setWordWrap(true);
    account_name_->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    account_name_->setAttribute(Qt::WA_TransparentForMouseEvents);
    identity_text->addWidget(account_name_);
    identity_text->addWidget(account_caption);
    identity->addLayout(identity_text, 1);
    home->addWidget(account_);
    devices_ = profile_entry(home->parentWidget(), QStringLiteral("账号安全与登录设备"), u"shield", false, true);
    devices_->setObjectName(QStringLiteral("settingsDevicesButton"));
    home->addWidget(devices_);
    connect(devices_, &QPushButton::clicked, this, &settings_dialog::devices_requested);
    bots_ = profile_entry(home->parentWidget(), QStringLiteral("机器人"), u"chat", false, true);
    bots_->setObjectName(QStringLiteral("settingsBotsButton"));
    home->addWidget(bots_);
    connect(bots_, &QPushButton::clicked, this, &settings_dialog::bots_requested);
    auto* blocked = profile_entry(home->parentWidget(), QStringLiteral("黑名单"), u"ban", false, true);
    blocked->setObjectName(QStringLiteral("settingsBlockedUsersButton"));
    home->addWidget(blocked);
    connect(blocked, &QPushButton::clicked, this, &settings_dialog::blocked_users_requested);
    static std::array<QString, 3> const section_names = {
        QStringLiteral("settingsNotificationsButton"), QStringLiteral("settingsAppearanceChatButton"), QStringLiteral("settingsDesktopWindowButton")};
    static constexpr QStringView kIcons[]{u"bell", u"palette", u"monitor"};
    for (int page = 1; page <= static_cast<int>(section_names.size()); ++page)
    {
        auto const index = static_cast<std::size_t>(page - 1);
        auto* button = profile_entry(home->parentWidget(), page_title(page), kIcons[index], false, true);
        button->setObjectName(section_names.at(index));
        home->addWidget(button);
        connect(button, &QPushButton::clicked, this, [this, page] { show_page(page); });
    }
    home->addSpacing(chat_theme::metrics().setting.home_gap);
    auto* logout = profile_entry(home->parentWidget(), QStringLiteral("退出登录"), u"logout", true);
    logout->setObjectName(QStringLiteral("settingsLogoutButton"));
    home->addWidget(logout);
    home->addStretch();
    connect(account_, &QToolButton::clicked, this, &settings_dialog::account_requested);
    connect(logout, &QPushButton::clicked, this, &settings_dialog::logout_requested);
}

void settings_dialog::build_notification_page()
{
    auto* notifications = make_page(*pages_, QStringLiteral("settingsNotifications"));
    desktop_ = checkbox(notifications, QStringLiteral("启用桌面通知"), QStringLiteral("settingsDesktopNotifications"));
    preview_ = checkbox(notifications, QStringLiteral("显示消息预览"), QStringLiteral("settingsMessagePreview"));
    hint(notifications,
         QStringLiteral("关闭消息预览后，通知仅显示 Chat 和“收到新消息”，不显示发送者、会话名称或消息内容。系统是否显示通知取决于桌面通知支持。"));
    notifications->addStretch();
    connect(desktop_,
            &QCheckBox::toggled,
            this,
            [this](bool enabled)
            {
                preview_->setEnabled(enabled);
                emit desktop_notifications_changed(enabled);
            });
    connect(preview_, &QCheckBox::toggled, this, &settings_dialog::message_preview_changed);
}

void settings_dialog::build_chat_page()
{
    auto* chat = make_page(*pages_, QStringLiteral("settingsAppearanceChat"));
    auto* appearance_label = hint(chat, QStringLiteral("外观主题"), QStringLiteral("settingsSectionHeading"));
    appearance_ = new QComboBox(chat->parentWidget());
    appearance_->setObjectName(QStringLiteral("settingsAppearanceMode"));
    appearance_->setAccessibleName(QStringLiteral("外观主题"));
    appearance_->addItem(QStringLiteral("跟随系统"), static_cast<int>(chat_appearance::kSystem));
    appearance_->addItem(QStringLiteral("浅色 · Daylight"), static_cast<int>(chat_appearance::kLight));
    appearance_->addItem(QStringLiteral("深色 · Midnight"), static_cast<int>(chat_appearance::kDark));
    appearance_->addItem(QStringLiteral("经典 · XP"), static_cast<int>(chat_appearance::kXp));
    appearance_->addItem(QStringLiteral("经典 · Mac OS 9"), static_cast<int>(chat_appearance::kPlatinum));
    appearance_->addItem(QStringLiteral("经典 · Mac OS X 10.6"), static_cast<int>(chat_appearance::kAqua));
    appearance_label->setBuddy(appearance_);
    chat->addWidget(appearance_);
    auto& themes = theme_manager::instance();
    appearance_->setCurrentIndex(appearance_->findData(static_cast<int>(themes.appearance())));
    connect(appearance_,
            &QComboBox::currentIndexChanged,
            this,
            [this](int) { theme_manager::instance().set_appearance(static_cast<chat_appearance>(appearance_->currentData().toInt())); });
    add_scale_choice(*chat);
    add_background_choices(*chat);
    control_enter_ = checkbox(chat, QStringLiteral("按 Ctrl+Enter 发送消息"), QStringLiteral("settingsControlEnter"));
    hint(chat, QStringLiteral("聊天窗口：Ctrl+Shift+F 打开高级搜索，Ctrl+F 搜索当前会话。"));
    hint(chat, QStringLiteral("默认按 Enter 发送，Shift+Enter 换行。启用后按 Ctrl+Enter 发送，Enter 换行。"));
    auto* reduce_motion = checkbox(chat, QStringLiteral("减少动态效果"), QStringLiteral("settingsReduceMotion"));
    reduce_motion->setChecked(motion::reduce_saved());
    connect(reduce_motion, &QCheckBox::toggled, this, [](bool reduce) { motion::save_reduce(reduce); });
    hint(chat, QStringLiteral("关闭弹窗、侧栏和滚动的过渡动画。系统开启减少动态效果时也会自动关闭。"));
    chat->addStretch();
    connect(control_enter_, &QCheckBox::toggled, this, &settings_dialog::control_enter_changed);
}

void settings_dialog::add_background_choices(QVBoxLayout& chat)
{
    auto& themes = theme_manager::instance();
    hint(&chat, QStringLiteral("聊天背景"), QStringLiteral("settingsSectionHeading"));
    auto* backgrounds = new QButtonGroup(this);
    auto* previews = new QHBoxLayout;
    const QStringList labels{QStringLiteral("纯色"), QStringLiteral("青绿"), QStringLiteral("晴空"), QStringLiteral("暖沙"), QStringLiteral("夜幕")};
    for (int id = 0; id < labels.size(); ++id)
    {
        const auto choice = static_cast<chat_background>(id);
        auto* preview = new QToolButton(chat.parentWidget());
        preview->setObjectName(QStringLiteral("chatBackground%1").arg(id));
        preview->setProperty("backgroundPreview", true);
        preview->setText(labels[id]);
        preview->setToolButtonStyle(Qt::ToolButtonTextUnderIcon);
        preview->setIconSize({chat_theme::metrics().setting.background_preview_width, chat_theme::metrics().setting.background_preview_height});
        preview->setCheckable(true);
        backgrounds->addButton(preview, id);
        previews->addWidget(preview, 1);
        auto update_preview = [this, preview, choice, &themes]
        {
            const auto scale = devicePixelRatioF();
            const auto size = preview->iconSize();
            QPixmap icon(size * scale);
            icon.setDevicePixelRatio(scale);
            icon.fill(Qt::transparent);
            {
                QPainter painter(&icon);
                paint_chat_background(painter, QRect(QPoint{}, size), choice);
            }
            preview->setIcon(QIcon(icon));
            preview->setChecked(choice == themes.background());
        };
        connect(&themes, &theme_manager::changed, preview, update_preview);
        connect(
            &themes, &theme_manager::background_changed, preview, [preview, choice, &themes] { preview->setChecked(choice == themes.background()); });
        update_preview();
    }
    connect(backgrounds, &QButtonGroup::idClicked, this, [&themes](int id) { themes.set_background(static_cast<chat_background>(id)); });
    chat.addLayout(previews);
}

void settings_dialog::add_scale_choice(QVBoxLayout& chat)
{
    auto* label = hint(&chat, QStringLiteral("界面缩放（重启后生效）"), QStringLiteral("settingsSectionHeading"));
    auto* scale = new QComboBox(chat.parentWidget());
    scale->setObjectName(QStringLiteral("settingsUiScale"));
    scale->setAccessibleName(QStringLiteral("界面缩放"));
    for (const int percent : ui_scale::kChoices)
    {
        scale->addItem(ui_scale::label(percent), percent);
    }
    scale->setCurrentIndex(scale->findData(ui_scale::saved_percent()));
    label->setBuddy(scale);
    chat.addWidget(scale);
    connect(scale, &QComboBox::currentIndexChanged, this, [scale](int) { ui_scale::save_percent(scale->currentData().toInt()); });
}

void settings_dialog::build_desktop_page()
{
    auto* desktop = make_page(*pages_, QStringLiteral("settingsDesktopWindow"));
    close_to_tray_ = checkbox(desktop, QStringLiteral("关闭窗口时最小化到托盘"), QStringLiteral("settingsCloseToTray"));
    hint(desktop, QStringLiteral("启用后可从托盘重新打开窗口，或从托盘菜单退出应用。"));
    tray_unavailable_ =
        hint(desktop, QStringLiteral("当前桌面没有可用的系统托盘，关闭窗口将退出应用。"), QStringLiteral("settingsTrayUnavailableHint"));
    desktop->addStretch();
    connect(close_to_tray_, &QCheckBox::toggled, this, &settings_dialog::close_to_tray_changed);
}

void settings_dialog::connect_navigation()
{
    auto& themes = theme_manager::instance();
    connect(back_, &QToolButton::clicked, this, [this] { show_page(0); });
    connect(close_, &QToolButton::clicked, this, &QDialog::reject);
    connect(this, &QDialog::finished, this, [this] { show_page(0); });
    connect(&themes,
            &theme_manager::changed,
            this,
            [this]
            {
                QSignalBlocker blocker(appearance_);
                appearance_->setCurrentIndex(appearance_->findData(static_cast<int>(theme_manager::instance().appearance())));
                refresh_header();
            });
    refresh_header();
    show_page(0);
}

void settings_dialog::set_account(QString username, QIcon avatar)
{
    account_->setEnabled(!username.isEmpty());
    account_name_->setText(username.isEmpty() ? QStringLiteral("未登录") : username);
    account_avatar_->setPixmap(avatar.pixmap(QSize(56, 56)));
}

void settings_dialog::set_options(bool desktop, bool preview, bool control_enter, bool close_to_tray, bool tray_available)
{
    QSignalBlocker desktop_blocker(desktop_);
    QSignalBlocker preview_blocker(preview_);
    QSignalBlocker control_blocker(control_enter_);
    QSignalBlocker tray_blocker(close_to_tray_);
    desktop_->setChecked(desktop);
    preview_->setChecked(preview);
    preview_->setEnabled(desktop);
    control_enter_->setChecked(control_enter);
    close_to_tray_->setChecked(close_to_tray);
    close_to_tray_->setEnabled(tray_available);
    tray_unavailable_->setVisible(!tray_available);
}

void settings_dialog::set_online(bool online) {
    devices_->setEnabled(online);
    bots_->setEnabled(online);
}

void settings_dialog::show_page(int page)
{
    pages_->setCurrentIndex(page);
    title_->setText(page_title(page));
    back_->setVisible(page != 0);
    setFocus(Qt::OtherFocusReason);
}

void settings_dialog::refresh_header()
{
    auto const& sizes = chat_theme::metrics().setting;
    arrange_title_row(*header_, *title_, *close_, QSizePolicy::Ignored);
    header_->setContentsMargins(sizes.header_margins);
    header_->setSpacing(sizes.header_spacing);
    for (auto* button : {back_, close_})
    {
        button->setFixedSize(sizes.header_button, sizes.header_button);
        button->setIconSize(chat_theme::metrics().icon.action_size());
    }
    close_->setIcon(svg_icon(u"close", themed("popup_title_icon"), chat_theme::metrics().icon.action_size()));
    back_->setIcon(svg_icon(u"back", themed("popup_title_icon"), chat_theme::metrics().icon.action_size()));
}

void settings_dialog::keyPressEvent(QKeyEvent* event)
{
    if (event->key() == Qt::Key_Escape && pages_->currentIndex() != 0)
    {
        show_page(0);
        event->accept();
        return;
    }
    QDialog::keyPressEvent(event);
}
