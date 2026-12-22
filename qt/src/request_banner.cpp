#include "request_banner.hpp"

#include <algorithm>

#include <QHBoxLayout>
#include <QLabel>
#include <QLayoutItem>
#include <QPushButton>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{
QLabel* make_label(QString const& text, QString const& name, QWidget* parent)
{
    auto* label = new QLabel(text, parent);
    label->setObjectName(name);
    label->setAttribute(Qt::WA_TransparentForMouseEvents);
    return label;
}

QPushButton* make_entry(QString const& name, QWidget* parent)
{
    auto* entry = new QPushButton(parent);
    entry->setObjectName(name);
    entry->setProperty("requestSummary", true);
    entry->setAutoDefault(false);
    entry->setCursor(Qt::PointingHandCursor);
    entry->setFixedHeight(chat_theme::metrics().conversation.row_height);
    return entry;
}

QHBoxLayout* entry_layout(QPushButton& entry, QLabel& avatar)
{
    avatar.setFixedSize(chat_theme::metrics().conversation.avatar, chat_theme::metrics().conversation.avatar);
    avatar.setAlignment(Qt::AlignCenter);
    auto* row = new QHBoxLayout(&entry);
    row->setContentsMargins(chat_theme::metrics().conversation.left, 0, chat_theme::metrics().conversation.right, 0);
    row->setSpacing(chat_theme::metrics().conversation.text_left - chat_theme::metrics().conversation.left -
                    chat_theme::metrics().conversation.avatar);
    row->addWidget(&avatar);
    return row;
}

QVBoxLayout* text_column(QLabel& title, QLabel& tag, QLabel* detail)
{
    auto* top = new QHBoxLayout;
    top->setContentsMargins(0, 0, 0, 0);
    top->setSpacing(chat_theme::metrics().sidebar.request_spacing);
    top->addWidget(&title, 1);
    top->addWidget(&tag);
    auto* column = new QVBoxLayout;
    column->setContentsMargins(0, 0, 0, 0);
    column->setSpacing(chat_theme::metrics().sidebar.request_column_spacing);
    column->addStretch();
    column->addLayout(top);
    if (detail)
    {
        detail->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
        column->addWidget(detail);
    }
    column->addStretch();
    return column;
}
}

request_banner::request_banner(avatar_cache& avatars, QWidget* parent) : QFrame(parent), avatars_(avatars)
{
    setObjectName(QStringLiteral("requestBanner"));
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    requests_ = new QVBoxLayout;
    requests_->setContentsMargins(0, 0, 0, 0);
    requests_->setSpacing(0);
    layout->addLayout(requests_);

    joins_ = make_entry(QStringLiteral("joinRequestSummary"), this);
    joins_icon_ = make_label({}, QStringLiteral("requestSummaryIcon"), joins_);
    auto* title = make_label(QStringLiteral("入群申请"), QStringLiteral("requestSummaryText"), joins_);
    joins_count_ = make_label({}, QStringLiteral("requestSummaryTag"), joins_);
    joins_detail_ = make_label({}, QStringLiteral("requestSummaryDetail"), joins_);
    entry_layout(*joins_, *joins_icon_)->addLayout(text_column(*title, *joins_count_, joins_detail_), 1);
    joins_->setAccessibleName(title->text());
    layout->addWidget(joins_);
    connect(joins_, &QPushButton::clicked, this, &request_banner::join_requests_requested);
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this](qint64 key)
            {
                if (std::ranges::any_of(incoming_, [key](pending_request const& request) { return request.user.id == key; }))
                {
                    rebuild();
                }
            });
    refresh_theme();
    set_join_requests(0);
    rebuild();
}

QPushButton* request_banner::make_request(pending_request const& request)
{
    auto const name = request.user.display_name();
    auto* entry = make_entry(QStringLiteral("friendRequestEntry"), this);
    auto* avatar = make_label({}, QStringLiteral("friendRequestEntryAvatar"), entry);
    avatar->setPixmap(
        avatar_icon(name, chat_theme::metrics().conversation.avatar, avatars_.image(request.user.id), static_cast<quint64>(request.user.id))
            .pixmap(chat_theme::metrics().conversation.avatar, chat_theme::metrics().conversation.avatar));
    auto* title = make_label(name, QStringLiteral("requestSummaryText"), entry);
    auto* tag = make_label(QStringLiteral("好友申请"), QStringLiteral("requestSummaryTag"), entry);
    entry_layout(*entry, *avatar)->addLayout(text_column(*title, *tag, nullptr), 1);
    entry->setAccessibleName(name);
    entry->setAccessibleDescription(tag->text());
    connect(entry, &QPushButton::clicked, this, [this, user = request.user.id, name] { emit details_requested(user, name); }, Qt::QueuedConnection);
    return entry;
}

void request_banner::set_requests(QList<pending_request> const& incoming)
{
    incoming_ = incoming;
    rebuild();
}

void request_banner::rebuild()
{
    while (auto* item = requests_->takeAt(0))
    {
        item->widget()->hide();
        item->widget()->deleteLater();
        delete item;
    }
    for (auto const& request : incoming_)
    {
        requests_->addWidget(make_request(request));
    }
    update_visibility();
}

void request_banner::set_join_requests(qint64 count)
{
    joins_detail_->setText(QStringLiteral("%1 个申请待处理").arg(count));
    joins_count_->setText(count > 99 ? QStringLiteral("99+") : QString::number(count));
    joins_->setAccessibleDescription(joins_detail_->text());
    joins_->setVisible(count > 0);
    update_visibility();
}

void request_banner::update_visibility() { setVisible(!incoming_.isEmpty() || !joins_->isHidden()); }

void request_banner::refresh_theme() { joins_icon_->setPixmap(svg_icon(u"groups", themed("text_secondary"), QSize(22, 22)).pixmap(22, 22)); }
