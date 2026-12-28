#include "navigation_drawer.hpp"

#include <QAbstractButton>
#include <QEasingCurve>
#include <QEvent>
#include <QFrame>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QMouseEvent>
#include <QPainter>
#include <QPushButton>
#include <QVBoxLayout>
#include <QSignalBlocker>
#include <QVariantAnimation>

#include <algorithm>

#include "avatar.hpp"
#include "icons.hpp"
#include "motion.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "toggle_switch.hpp"

namespace
{

constexpr int kDividerHeight = 1;
}

navigation_drawer::navigation_drawer(QWidget& host, QWidget const& covered) : QWidget(&host), covered_(covered)
{
    setObjectName(QStringLiteral("navigationDrawerScrim"));
    setAttribute(Qt::WA_NoSystemBackground);
    setFocusPolicy(Qt::StrongFocus);
    hide();
    host.installEventFilter(this);

    sheet_ = new QFrame(this);
    sheet_->setObjectName(QStringLiteral("navigationDrawer"));
    sheet_->setAccessibleName(QStringLiteral("主菜单"));
    auto* layout = new QVBoxLayout(sheet_);
    layout->setContentsMargins(chat_theme::metrics().drawer.margins);
    layout->setSpacing(0);

    account_ = new QPushButton(sheet_);
    account_->setObjectName(QStringLiteral("drawerAccount"));
    account_->setAccessibleName(QStringLiteral("我的资料"));
    account_->setCursor(Qt::PointingHandCursor);
    account_->setAutoDefault(false);
    identity_ = new QHBoxLayout(account_);
    avatar_ = new QLabel(account_);
    identity_->addWidget(avatar_);
    auto* text = new QVBoxLayout;
    text->setSpacing(0);
    text->addStretch();
    name_ = new QLabel(account_);
    name_->setObjectName(QStringLiteral("drawerAccountName"));
    name_->setTextFormat(Qt::PlainText);
    username_ = new QLabel(account_);
    username_->setObjectName(QStringLiteral("drawerAccountUsername"));
    username_->setTextFormat(Qt::PlainText);
    for (auto* label : {avatar_, name_, username_})
    {
        label->setAttribute(Qt::WA_TransparentForMouseEvents);
    }
    text->addWidget(name_);
    text->addWidget(username_);
    text->addStretch();
    identity_->addLayout(text, 1);
    layout->addWidget(account_);
    connect(account_, &QPushButton::clicked, this, [this] { choose(&navigation_drawer::account_requested); });

    auto* divider = new QFrame(sheet_);
    divider->setObjectName(QStringLiteral("drawerDivider"));
    divider->setFixedHeight(kDividerHeight);
    layout->addWidget(divider);
    layout->addSpacing(chat_theme::metrics().drawer.divider_gap);

    layout->addWidget(
        add_item(QStringLiteral("好友"), QStringLiteral("drawerContacts"), QStringLiteral("contacts"), &navigation_drawer::contacts_requested));
    layout->addWidget(
        add_item(QStringLiteral("群聊"), QStringLiteral("drawerGroups"), QStringLiteral("groups"), &navigation_drawer::groups_requested));
    bookmarks_ =
        add_item(QStringLiteral("收藏"), QStringLiteral("drawerBookmarks"), QStringLiteral("bookmark"), &navigation_drawer::bookmarks_requested);
    layout->addWidget(bookmarks_);
    layout->addWidget(
        add_item(QStringLiteral("设置"), QStringLiteral("drawerSettings"), QStringLiteral("settings"), &navigation_drawer::settings_requested));
    layout->addStretch();

    auto* night_row = new QWidget(sheet_);
    night_row->setObjectName(QStringLiteral("drawerNightRow"));
    auto* night_layout = new QHBoxLayout(night_row);
    night_icon_ = new QLabel(night_row);
    night_icon_->setFixedSize(chat_theme::metrics().icon.action_size());
    night_layout->addWidget(night_icon_);
    auto* night_label = new QLabel(QStringLiteral("夜间模式"), night_row);
    night_label->setObjectName(QStringLiteral("drawerItemText"));
    night_layout->addWidget(night_label, 1);
    night_ = new toggle_switch(night_row);
    night_->setObjectName(QStringLiteral("drawerNightMode"));
    night_->setAccessibleName(QStringLiteral("夜间模式"));
    night_layout->addWidget(night_);
    layout->addWidget(night_row);
    connect(night_,
            &QAbstractButton::toggled,
            this,
            [](bool dark) { theme_manager::instance().set_appearance(dark ? chat_appearance::kDark : chat_appearance::kLight); });

    animation_ = new QVariantAnimation(this);
    animation_->setEasingCurve(QEasingCurve::OutCubic);
    connect(animation_,
            &QVariantAnimation::valueChanged,
            this,
            [this](QVariant const& value)
            {
                progress_ = value.toReal();
                layout_sheet();
                update();
            });
    connect(animation_,
            &QVariantAnimation::finished,
            this,
            [this]
            {
                if (!open_)
                {
                    hide();
                }
            });
    refresh_theme();
}

QPushButton* navigation_drawer::add_item(QString const& text, QString const& name, QString const& icon, void (navigation_drawer::*signal)())
{
    auto* item = new QPushButton(sheet_);
    item->setObjectName(name);
    item->setProperty("drawerItem", true);
    item->setAccessibleName(text);
    item->setCursor(Qt::PointingHandCursor);
    item->setAutoDefault(false);
    auto* row = new QHBoxLayout(item);
    auto* glyph = new QLabel(item);
    glyph->setFixedSize(chat_theme::metrics().icon.action_size());
    auto* label = new QLabel(text, item);
    label->setObjectName(QStringLiteral("drawerItemText"));
    for (auto* part : {glyph, label})
    {
        part->setAttribute(Qt::WA_TransparentForMouseEvents);
    }
    row->addWidget(glyph);
    row->addWidget(label, 1);
    items_.push_back({glyph, icon});
    connect(item, &QPushButton::clicked, this, [this, signal] { choose(signal); });
    return item;
}

void navigation_drawer::choose(void (navigation_drawer::*signal)())
{
    close();
    emit(this->*signal)();
}

void navigation_drawer::open()
{
    if (open_)
    {
        return;
    }
    open_ = true;
    {
        QSignalBlocker const blocker(night_);
        night_->setChecked(theme_manager::instance().is_dark());
    }
    setGeometry(parentWidget()->rect());
    show();
    raise();
    setFocus(Qt::PopupFocusReason);
    animation_->stop();
    animation_->setDuration(motion::duration(motion::kStandardMs));
    animation_->setStartValue(progress_);
    animation_->setEndValue(1.0);
    animation_->start();
}

void navigation_drawer::close()
{
    if (!open_)
    {
        return;
    }
    open_ = false;
    animation_->stop();
    animation_->setDuration(motion::duration(motion::kStandardMs));
    animation_->setStartValue(progress_);
    animation_->setEndValue(0.0);
    animation_->start();
}

void navigation_drawer::set_account(qint64 user, QString const& name, QString const& username, QPixmap const& avatar)
{
    user_ = user;
    display_name_ = name.isEmpty() ? username : name;
    avatar_image_ = avatar;
    name_->setText(display_name_);
    username_->setText(username.isEmpty() ? QString{} : QStringLiteral("@") + username);
    username_->setVisible(!username.isEmpty() && username != display_name_);
    account_->setEnabled(user > 0);
    refresh_avatar();
}

void navigation_drawer::set_online(bool online) { bookmarks_->setEnabled(online); }

void navigation_drawer::refresh_avatar()
{
    avatar_->setPixmap(avatar_icon(display_name_, chat_theme::metrics().drawer.avatar, avatar_image_, static_cast<quint64>(user_))
                           .pixmap(chat_theme::metrics().drawer.avatar, chat_theme::metrics().drawer.avatar));
}

void navigation_drawer::refresh_theme()
{
    auto const& sizes = chat_theme::metrics().drawer;
    account_->setFixedHeight(chat_theme::metrics().sidebar.header_height() - kDividerHeight);
    identity_->setContentsMargins(sizes.identity_margins);
    identity_->setSpacing(sizes.identity_spacing);
    avatar_->setFixedSize(sizes.avatar, sizes.avatar);
    for (auto* row : sheet_->findChildren<QWidget*>(Qt::FindDirectChildrenOnly))
    {
        if (row->property("drawerItem").toBool() || row->objectName() == QStringLiteral("drawerNightRow"))
        {
            row->setFixedHeight(sizes.row_height);
            row->layout()->setContentsMargins(sizes.row_margins);
            row->layout()->setSpacing(sizes.row_spacing);
        }
    }
    for (auto const& [glyph, icon] : items_)
    {
        glyph->setPixmap(
            svg_icon(icon, themed("navigation_icon"), chat_theme::metrics().icon.action_size()).pixmap(chat_theme::metrics().icon.action_size()));
    }
    night_icon_->setPixmap(
        svg_icon(u"moon", themed("navigation_icon"), chat_theme::metrics().icon.action_size()).pixmap(chat_theme::metrics().icon.action_size()));
    {
        QSignalBlocker const blocker(night_);
        night_->setChecked(theme_manager::instance().is_dark());
    }
    refresh_avatar();
    update();
}

void navigation_drawer::layout_sheet()
{
    auto const width = std::min(covered_.width(), this->width());
    sheet_->setGeometry(static_cast<int>(-width * (1.0 - progress_)), 0, width, height());
}

bool navigation_drawer::eventFilter(QObject* object, QEvent* event)
{
    if (object == parentWidget() && event->type() == QEvent::Resize)
    {
        setGeometry(parentWidget()->rect());
        layout_sheet();
    }
    return QWidget::eventFilter(object, event);
}

void navigation_drawer::mousePressEvent(QMouseEvent* event)
{
    if (!sheet_->geometry().contains(event->position().toPoint()))
    {
        close();
        event->accept();
        return;
    }
    QWidget::mousePressEvent(event);
}

void navigation_drawer::keyPressEvent(QKeyEvent* event)
{
    if (event->key() == Qt::Key_Escape)
    {
        close();
        event->accept();
        return;
    }
    if (event->key() == Qt::Key_Down || event->key() == Qt::Key_Up)
    {
        focusNextPrevChild(event->key() == Qt::Key_Down);
        event->accept();
        return;
    }
    QWidget::keyPressEvent(event);
}

bool navigation_drawer::focusNextPrevChild(bool next)
{
    QList<QWidget*> chain;
    for (auto* widget : sheet_->findChildren<QWidget*>())
    {
        if (widget->isVisible() && widget->isEnabled() && (widget->focusPolicy() & Qt::TabFocus))
        {
            chain.push_back(widget);
        }
    }
    if (chain.isEmpty())
    {
        return true;
    }
    auto const current = chain.indexOf(focusWidget());
    auto const count = static_cast<int>(chain.size());
    auto const target = current < 0 ? (next ? 0 : count - 1) : (current + (next ? 1 : count - 1)) % count;
    chain[target]->setFocus(next ? Qt::TabFocusReason : Qt::BacktabFocusReason);
    return true;
}

void navigation_drawer::paintEvent(QPaintEvent*)
{
    QPainter painter(this);
    auto scrim = themed("scrim");
    scrim.setAlphaF(static_cast<float>(themed_opacity("scrim") * progress_));
    painter.fillRect(rect(), scrim);
}
