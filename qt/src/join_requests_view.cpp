#include "join_requests_view.hpp"

#include <QLabel>
#include <QScrollBar>
#include <QTimer>
#include <QVBoxLayout>

#include <algorithm>

#include "avatar.hpp"
#include "empty_state.hpp"
#include "request_row.hpp"
#include "theme_metrics.hpp"

namespace
{
constexpr int kResolvedLingerMs = 4000;
constexpr int kLoadAheadPx = 48;
constexpr int kRejectChoice = 0;
constexpr int kAcceptChoice = 1;
}

join_requests_view::join_requests_view(avatar_cache& avatars, bool titled, QWidget* parent) : QScrollArea(parent), avatars_(avatars), titled_(titled)
{
    setObjectName(QStringLiteral("joinRequestsView"));
    setWidgetResizable(true);
    setFrameShape(QFrame::NoFrame);
    setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto* content = new QWidget(this);
    content->setObjectName(QStringLiteral("joinRequestsContent"));
    auto* layout = new QVBoxLayout(content);
    layout->setContentsMargins(chat_theme::metrics().list.join_requests_margins);
    layout->setSpacing(0);
    sections_ = new QVBoxLayout;
    sections_->setContentsMargins(0, 0, 0, 0);
    sections_->setSpacing(0);
    layout->addLayout(sections_);
    layout->addStretch();
    setWidget(content);
    empty_ = new empty_state(*viewport(), QStringLiteral("joinRequestsEmpty"));
    connect(verticalScrollBar(), &QScrollBar::valueChanged, this, &join_requests_view::load_more_if_needed);
    connect(verticalScrollBar(), &QScrollBar::rangeChanged, this, &join_requests_view::load_more_if_needed);
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this](qint64 user)
            {
                for (auto const& part : parts_)
                {
                    if (auto* row = part->by_user.value(user))
                    {
                        row->set_avatar(avatars_.image(user));
                    }
                }
            });
    update_state();
}

join_requests_view::section* join_requests_view::find(qint64 conversation)
{
    auto found = std::ranges::find(parts_, conversation, [](auto const& part) { return part->id; });
    return found == parts_.end() ? nullptr : found->get();
}

join_requests_view::section const* join_requests_view::find(qint64 conversation) const
{
    auto found = std::ranges::find(parts_, conversation, [](auto const& part) { return part->id; });
    return found == parts_.end() ? nullptr : found->get();
}

bool join_requests_view::has_group(qint64 conversation) const { return find(conversation) != nullptr; }

void join_requests_view::set_groups(QList<group> const& groups)
{
    std::vector<std::unique_ptr<section>> kept;
    for (auto const& entry : groups)
    {
        auto found = std::ranges::find(parts_, entry.id, [](auto const& part) { return part ? part->id : 0; });
        std::unique_ptr<section> part;
        if (found != parts_.end())
        {
            part = std::move(*found);
        }
        else
        {
            part = std::make_unique<section>();
            part->id = entry.id;
            part->box = new QWidget(widget());
            auto* box = new QVBoxLayout(part->box);
            box->setContentsMargins(0, 0, 0, 0);
            box->setSpacing(0);
            part->heading = new QLabel(part->box);
            part->heading->setObjectName(QStringLiteral("requestHeading"));
            part->heading->setContentsMargins(chat_theme::metrics().list.join_requests_heading_margins);
            part->heading->setVisible(titled_);
            box->addWidget(part->heading);
            part->rows = new QVBoxLayout;
            part->rows->setContentsMargins(0, 0, 0, 0);
            part->rows->setSpacing(0);
            box->addLayout(part->rows);
        }
        part->heading->setText(entry.title);
        sections_->removeWidget(part->box);
        sections_->addWidget(part->box);
        kept.push_back(std::move(part));
    }
    for (auto& part : parts_)
    {
        if (part)
        {
            part->box->deleteLater();
        }
    }
    parts_ = std::move(kept);
    update_state();
}

void join_requests_view::begin_loading(qint64 conversation)
{
    if (auto* part = find(conversation))
    {
        part->loading = true;
        part->error.clear();
        update_state();
    }
}

void join_requests_view::set_requests(qint64 conversation, QList<pending_request> const& requests, qint64 next, bool older)
{
    auto* part = find(conversation);
    if (!part)
    {
        return;
    }
    part->loading = false;
    part->loading_more = false;
    part->error.clear();
    part->next = next;
    QList<request_row*> previous;
    for (int i = 0; i < part->rows->count(); ++i)
    {
        previous.push_back(static_cast<request_row*>(part->rows->itemAt(i)->widget()));
    }
    QList<request_row*> order = older ? previous : QList<request_row*>{};
    for (auto const& request : requests)
    {
        auto* row = row_for(*part, request);
        if (!order.contains(row))
        {
            order.push_back(row);
        }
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
        part->by_user.remove(row->user());
        row->deleteLater();
    }
    for (auto* row : previous)
    {
        part->rows->removeWidget(row);
    }
    for (auto* row : order)
    {
        part->rows->addWidget(row);
    }
    update_state();
    QTimer::singleShot(0, this, &join_requests_view::load_more_if_needed);
}

request_row* join_requests_view::row_for(section& part, pending_request const& request)
{
    avatars_.observe(request.user.id, request.user.avatar);
    if (auto* row = part.by_user.value(request.user.id))
    {
        if (!row->resolved())
        {
            row->set_request(request);
        }
        return row;
    }
    auto* row = new request_row(request,
                                {{kRejectChoice, QStringLiteral("拒绝"), QStringLiteral("joinRequestRejectButton"), QStringLiteral("已拒绝")},
                                 {kAcceptChoice, QStringLiteral("通过"), QStringLiteral("joinRequestAcceptButton"), QStringLiteral("已通过"), true}},
                                part.box);
    row->setAccessibleDescription(QStringLiteral("申请加入群聊"));
    row->set_available(available_);
    row->set_avatar(avatars_.image(request.user.id));
    part.by_user.insert(request.user.id, row);
    auto const conversation = part.id;
    connect(row,
            &request_row::chosen,
            this,
            [this, row, conversation](int choice)
            {
                row->set_busy(true);
                emit response_requested(conversation, row->user(), choice == kAcceptChoice);
            });
    connect(row, &request_row::details_requested, this, [this, row] { emit user_requested(row->user(), row->username()); });
    return row;
}

void join_requests_view::set_error(qint64 conversation, QString const& message)
{
    if (auto* part = find(conversation))
    {
        part->loading = false;
        part->loading_more = false;
        part->error = message;
        update_state();
    }
}

void join_requests_view::finish_response(qint64 conversation, qint64 user, bool accept, bool succeeded)
{
    auto* part = find(conversation);
    auto* row = part ? part->by_user.value(user) : nullptr;
    if (!row)
    {
        return;
    }
    if (!succeeded)
    {
        row->set_busy(false);
        return;
    }
    row->resolve(accept ? kAcceptChoice : kRejectChoice);
    QTimer::singleShot(kResolvedLingerMs,
                       row,
                       [this, conversation, row]
                       {
                           if (auto* current = find(conversation))
                           {
                               drop(*current, row);
                           }
                       });
    update_state();
}

void join_requests_view::drop(section& part, request_row* row)
{
    if (part.by_user.value(row->user()) == row)
    {
        part.by_user.remove(row->user());
    }
    part.rows->removeWidget(row);
    row->deleteLater();
    update_state();
}

void join_requests_view::set_connection_available(bool available)
{
    available_ = available;
    for (auto const& part : parts_)
    {
        for (auto* row : part->by_user)
        {
            row->set_available(available);
        }
    }
}

qint64 join_requests_view::pending_count(qint64 conversation) const
{
    auto const* part = find(conversation);
    if (!part)
    {
        return 0;
    }
    return std::ranges::count_if(part->by_user, [](request_row const* row) { return !row->resolved(); });
}

void join_requests_view::update_state()
{
    int rows = 0;
    bool loading = false;
    QString error;
    for (auto const& part : parts_)
    {
        auto const count = part->rows->count();
        rows += count;
        loading = loading || part->loading;
        if (error.isEmpty())
        {
            error = part->error;
        }
        part->box->setVisible(count > 0);
    }
    if (rows > 0)
    {
        empty_->set_message({}, u"groups", {});
        return;
    }
    if (loading)
    {
        empty_->set_loading(QStringLiteral("正在加载申请…"));
        return;
    }
    empty_->set_message(error.isEmpty() ? QStringLiteral("暂无待处理的入群申请") : error,
                        u"groups",
                        error.isEmpty() ? QStringLiteral("新的申请会显示在这里") : QString{});
}

void join_requests_view::load_more_if_needed()
{
    auto* bar = verticalScrollBar();
    if (bar->value() < bar->maximum() - kLoadAheadPx)
    {
        return;
    }
    for (auto const& part : parts_)
    {
        if (part->next > 0 && !part->loading && !part->loading_more && available_)
        {
            part->loading_more = true;
            emit more_requested(part->id, part->next);
            return;
        }
    }
}
