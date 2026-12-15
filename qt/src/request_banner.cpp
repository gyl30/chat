#include "request_banner.hpp"

#include <QHBoxLayout>
#include <QLabel>
#include <QPushButton>
#include <QTimer>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "friend_request_row.hpp"
#include "icons.hpp"
#include "request_row.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{
constexpr int kResolvedLingerMs = 4000;
}

request_banner::request_banner(avatar_cache& avatars, QWidget* parent) : QFrame(parent), avatars_(avatars)
{
    setObjectName(QStringLiteral("requestBanner"));
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    friends_ = make_summary(QStringLiteral("friendRequestSummary"));
    joins_ = make_summary(QStringLiteral("joinRequestSummary"));
    layout->addWidget(friends_.button);
    layout->addWidget(joins_.button);
    connect(friends_.button, &QPushButton::clicked, this, &request_banner::open_requested);
    connect(joins_.button, &QPushButton::clicked, this, &request_banner::join_requests_requested);
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this](qint64 user)
            {
                if (row_ && row_->user() == user)
                {
                    row_->set_avatar(avatars_.image(user));
                }
            });
    refresh_theme();
    rebuild();
}

request_banner::summary request_banner::make_summary(QString const& name)
{
    summary part;
    part.button = new QPushButton(this);
    part.button->setObjectName(name);
    part.button->setProperty("requestSummary", true);
    part.button->setAutoDefault(false);
    part.button->setCursor(Qt::PointingHandCursor);
    part.button->setFixedHeight(56);
    auto* row = new QHBoxLayout(part.button);
    row->setContentsMargins(16, 8, 16, 8);
    row->setSpacing(12);
    part.icon = new QLabel(part.button);
    part.icon->setObjectName(QStringLiteral("requestSummaryIcon"));
    part.icon->setFixedSize(40, 40);
    part.icon->setAlignment(Qt::AlignCenter);
    row->addWidget(part.icon);
    part.text = new QLabel(part.button);
    part.text->setObjectName(QStringLiteral("requestSummaryText"));
    row->addWidget(part.text, 1);
    part.arrow = new QLabel(part.button);
    part.arrow->setFixedSize(16, 16);
    row->addWidget(part.arrow);
    for (auto* label : {part.icon, part.text, part.arrow})
    {
        label->setAttribute(Qt::WA_TransparentForMouseEvents);
    }
    return part;
}

void request_banner::set_requests(QList<pending_request> const& incoming)
{
    incoming_ = incoming;
    if (!held_)
    {
        rebuild();
    }
}

void request_banner::set_join_requests(qint64 count)
{
    join_count_ = count;
    joins_.text->setText(QStringLiteral("%1 个入群申请待处理").arg(count));
    joins_.button->setAccessibleName(joins_.text->text());
    update_visibility();
}

void request_banner::update_visibility()
{
    auto const count = incoming_.size();
    friends_.button->setVisible(count > 1);
    joins_.button->setVisible(join_count_ > 0);
    setVisible(count > 0 || join_count_ > 0 || held_);
}

void request_banner::rebuild()
{
    auto const count = incoming_.size();
    friends_.text->setText(QStringLiteral("%1 个新的好友申请").arg(count));
    friends_.button->setAccessibleName(friends_.text->text());
    update_visibility();
    if (count == 1 && row_ && row_->user() == incoming_.front().user.id)
    {
        row_->set_request(incoming_.front());
        return;
    }
    if (row_)
    {
        row_->deleteLater();
        row_ = nullptr;
    }
    if (count != 1)
    {
        return;
    }
    row_ = make_friend_request_row(incoming_.front(), true, this);
    row_->setObjectName(QStringLiteral("friendRequestBannerRow"));
    row_->set_available(available_);
    row_->set_avatar(avatars_.image(row_->user()));
    static_cast<QVBoxLayout*>(layout())->insertWidget(1, row_);
    auto* row = row_;
    connect(row,
            &request_row::chosen,
            this,
            [this, row](int choice) { emit action_requested(row->user(), row->username(), static_cast<friend_action>(choice)); });
    connect(row, &request_row::details_requested, this, [this, row] { emit details_requested(row->user(), row->username()); });
    connect(row, &request_row::follow_up_requested, this, [this, row] { emit chat_requested(row->user(), row->username()); });
}

void request_banner::set_busy(qint64 user, bool busy)
{
    if (row_ && row_->user() == user)
    {
        row_->set_busy(busy);
    }
}

void request_banner::set_connection_available(bool available)
{
    available_ = available;
    if (row_)
    {
        row_->set_available(available);
    }
}

void request_banner::resolve(qint64 user, friend_action action)
{
    if (!row_ || row_->user() != user || !row_->isVisible())
    {
        return;
    }
    row_->resolve(static_cast<int>(action));
    held_ = user;
    QTimer::singleShot(kResolvedLingerMs,
                       this,
                       [this, user]
                       {
                           if (held_ == user)
                           {
                               held_ = 0;
                               if (row_ && row_->user() == user)
                               {
                                   row_->deleteLater();
                                   row_ = nullptr;
                               }
                               rebuild();
                           }
                       });
}

void request_banner::refresh_theme()
{
    friends_.icon->setPixmap(svg_icon(u"user-plus", themed("accent"), QSize(22, 22)).pixmap(22, 22));
    joins_.icon->setPixmap(svg_icon(u"groups", themed("accent"), QSize(22, 22)).pixmap(22, 22));
    for (auto* arrow : {friends_.arrow, joins_.arrow})
    {
        arrow->setPixmap(svg_icon(u"chevron-right", themed("text_secondary"), QSize(16, 16)).pixmap(16, 16));
    }
}
