#include "friend_request_banner.hpp"

#include <QHBoxLayout>
#include <QLabel>
#include <QPushButton>
#include <QTimer>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "friend_request_row.hpp"
#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{
constexpr int kResolvedLingerMs = 4000;
}

friend_request_banner::friend_request_banner(avatar_cache& avatars, QWidget* parent) : QFrame(parent), avatars_(avatars)
{
    setObjectName(QStringLiteral("friendRequestBanner"));
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    summary_ = new QPushButton(this);
    summary_->setObjectName(QStringLiteral("friendRequestSummary"));
    summary_->setAutoDefault(false);
    summary_->setCursor(Qt::PointingHandCursor);
    summary_->setFixedHeight(56);
    auto* summary_layout = new QHBoxLayout(summary_);
    summary_layout->setContentsMargins(16, 8, 16, 8);
    summary_layout->setSpacing(12);
    summary_icon_ = new QLabel(summary_);
    summary_icon_->setObjectName(QStringLiteral("friendRequestSummaryIcon"));
    summary_icon_->setFixedSize(40, 40);
    summary_icon_->setAlignment(Qt::AlignCenter);
    summary_layout->addWidget(summary_icon_);
    summary_text_ = new QLabel(summary_);
    summary_text_->setObjectName(QStringLiteral("friendRequestSummaryText"));
    summary_layout->addWidget(summary_text_, 1);
    summary_arrow_ = new QLabel(summary_);
    summary_arrow_->setFixedSize(16, 16);
    summary_layout->addWidget(summary_arrow_);
    for (auto* label : {summary_icon_, summary_text_, summary_arrow_})
    {
        label->setAttribute(Qt::WA_TransparentForMouseEvents);
    }
    layout->addWidget(summary_);
    connect(summary_, &QPushButton::clicked, this, &friend_request_banner::open_requested);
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

void friend_request_banner::set_requests(QList<friend_request_data> const& incoming)
{
    incoming_ = incoming;
    if (!held_)
    {
        rebuild();
    }
}

void friend_request_banner::rebuild()
{
    auto const count = incoming_.size();
    setVisible(count > 0);
    summary_->setVisible(count > 1);
    summary_text_->setText(QStringLiteral("%1 个新的好友申请").arg(count));
    summary_->setAccessibleName(summary_text_->text());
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
    row_ = new friend_request_row(incoming_.front(), friend_request_row::direction::kIncoming, this);
    row_->setObjectName(QStringLiteral("friendRequestBannerRow"));
    row_->set_available(available_);
    row_->set_avatar(avatars_.image(row_->user()));
    layout()->addWidget(row_);
    auto* row = row_;
    connect(row,
            &friend_request_row::action_requested,
            this,
            [this, row](friend_action action) { emit action_requested(row->user(), row->username(), action); });
    connect(row, &friend_request_row::details_requested, this, [this, row] { emit details_requested(row->user(), row->username()); });
    connect(row, &friend_request_row::chat_requested, this, [this, row] { emit chat_requested(row->user(), row->username()); });
}

void friend_request_banner::set_busy(qint64 user, bool busy)
{
    if (row_ && row_->user() == user)
    {
        row_->set_busy(busy);
    }
}

void friend_request_banner::set_connection_available(bool available)
{
    available_ = available;
    if (row_)
    {
        row_->set_available(available);
    }
}

void friend_request_banner::resolve(qint64 user, friend_action action)
{
    if (!row_ || row_->user() != user || !isVisible())
    {
        return;
    }
    row_->resolve(action);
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

void friend_request_banner::refresh_theme()
{
    summary_icon_->setPixmap(svg_icon(u"user-plus", themed("accent"), QSize(22, 22)).pixmap(22, 22));
    summary_arrow_->setPixmap(svg_icon(u"chevron-right", themed("text_secondary"), QSize(16, 16)).pixmap(16, 16));
}
