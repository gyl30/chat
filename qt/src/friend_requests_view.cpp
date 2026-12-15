#include "friend_requests_view.hpp"

#include <QLabel>
#include <QTimer>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "empty_state.hpp"

namespace
{
constexpr int kResolvedLingerMs = 4000;
}

friend_requests_view::friend_requests_view(avatar_cache& avatars, QWidget* parent) : QScrollArea(parent), avatars_(avatars)
{
    setObjectName(QStringLiteral("friendRequestsView"));
    setWidgetResizable(true);
    setFrameShape(QFrame::NoFrame);
    setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto* content = new QWidget(this);
    content->setObjectName(QStringLiteral("friendRequestsContent"));
    auto* layout = new QVBoxLayout(content);
    layout->setContentsMargins(0, 4, 0, 12);
    layout->setSpacing(0);
    auto add_section = [content, layout](section& part, QString const& name, friend_request_row::direction way)
    {
        part.way = way;
        part.heading = new QLabel(content);
        part.heading->setObjectName(QStringLiteral("friendRequestHeading"));
        part.heading->setContentsMargins(16, 14, 16, 6);
        layout->addWidget(part.heading);
        auto* rows = new QWidget(content);
        rows->setObjectName(name);
        part.rows = new QVBoxLayout(rows);
        part.rows->setContentsMargins(0, 0, 0, 0);
        part.rows->setSpacing(0);
        layout->addWidget(rows);
    };
    add_section(incoming_, QStringLiteral("incomingFriendRequests"), friend_request_row::direction::kIncoming);
    add_section(outgoing_, QStringLiteral("outgoingFriendRequests"), friend_request_row::direction::kOutgoing);
    layout->addStretch();
    setWidget(content);
    empty_ = new empty_state(*viewport(), QStringLiteral("friendRequestsEmpty"));
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this](qint64 user)
            {
                if (auto* row = rows_.value(user))
                {
                    row->set_avatar(avatars_.image(user));
                }
            });
    update_sections();
}

void friend_requests_view::set_requests(QList<friend_request_data> const& incoming, QList<friend_request_data> const& outgoing)
{
    error_.clear();
    fill(incoming_, incoming);
    fill(outgoing_, outgoing);
    update_sections();
}

void friend_requests_view::fill(section& part, QList<friend_request_data> const& requests)
{
    QList<friend_request_row*> previous;
    for (int i = 0; i < part.rows->count(); ++i)
    {
        previous.push_back(static_cast<friend_request_row*>(part.rows->itemAt(i)->widget()));
    }
    QList<friend_request_row*> order;
    for (auto const& request : requests)
    {
        order.push_back(row_for(request, part.way));
    }
    for (qsizetype i = 0; i < previous.size(); ++i)
    {
        auto* row = previous[i];
        if (order.contains(row))
        {
            continue;
        }
        if (row->resolved())
        {
            order.insert(std::min(i, order.size()), row);
            continue;
        }
        rows_.remove(row->user());
        row->deleteLater();
    }
    for (auto* row : previous)
    {
        part.rows->removeWidget(row);
    }
    for (auto* row : order)
    {
        part.rows->addWidget(row);
    }
}

friend_request_row* friend_requests_view::row_for(friend_request_data const& request, friend_request_row::direction way)
{
    avatars_.observe(request.user.id, request.user.avatar);
    if (auto* row = rows_.value(request.user.id))
    {
        if (!row->resolved())
        {
            row->set_request(request);
        }
        return row;
    }
    auto* row = new friend_request_row(request, way, widget());
    row->set_available(available_);
    row->set_avatar(avatars_.image(request.user.id));
    rows_.insert(request.user.id, row);
    auto const user = request.user.id;
    connect(row,
            &friend_request_row::action_requested,
            this,
            [this, row](friend_action action) { emit action_requested(row->user(), row->username(), action); });
    connect(row, &friend_request_row::details_requested, this, [this, row] { emit details_requested(row->user(), row->username()); });
    connect(row, &friend_request_row::chat_requested, this, [this, row] { emit chat_requested(row->user(), row->username()); });
    connect(row,
            &QObject::destroyed,
            this,
            [this, user, row]
            {
                if (rows_.value(user) == row)
                {
                    rows_.remove(user);
                }
            });
    return row;
}

void friend_requests_view::set_busy(qint64 user, bool busy)
{
    if (auto* row = rows_.value(user))
    {
        row->set_busy(busy);
    }
}

void friend_requests_view::set_connection_available(bool available)
{
    available_ = available;
    for (auto* row : rows_)
    {
        row->set_available(available);
    }
}

void friend_requests_view::resolve(qint64 user, friend_action action)
{
    auto* row = rows_.value(user);
    if (!row)
    {
        return;
    }
    row->resolve(action);
    QTimer::singleShot(kResolvedLingerMs,
                       row,
                       [this, row]
                       {
                           rows_.remove(row->user());
                           row->deleteLater();
                           QTimer::singleShot(0, this, &friend_requests_view::update_sections);
                       });
}

void friend_requests_view::set_error(QString const& message)
{
    error_ = message;
    update_sections();
}

void friend_requests_view::update_sections()
{
    auto count = [this](section const& part)
    {
        int rows = 0;
        for (int i = 0; i < part.rows->count(); ++i)
        {
            rows += rows_.values().contains(static_cast<friend_request_row*>(part.rows->itemAt(i)->widget())) ? 1 : 0;
        }
        return rows;
    };
    auto const incoming = count(incoming_);
    auto const outgoing = count(outgoing_);
    incoming_.heading->setText(QStringLiteral("收到的申请"));
    incoming_.heading->setVisible(incoming > 0);
    outgoing_.heading->setText(QStringLiteral("已发出 · 等待对方确认"));
    outgoing_.heading->setVisible(outgoing > 0);
    empty_->set_message(!error_.isEmpty()                ? error_
                        : incoming == 0 && outgoing == 0 ? QStringLiteral("暂无好友申请")
                                                         : QString{},
                        u"contacts",
                        error_.isEmpty() && incoming == 0 && outgoing == 0 ? QStringLiteral("新的申请会显示在这里") : QString{});
}
