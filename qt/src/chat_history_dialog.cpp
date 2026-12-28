#include "chat_history_dialog.hpp"

#include <algorithm>
#include <utility>

#include <QAction>
#include <QDateTime>
#include <QDesktopServices>
#include <QPainter>
#include <QStyledItemDelegate>
#include <QTimer>
#include <QClipboard>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QLabel>
#include <QListWidget>
#include <QMenu>
#include <QPushButton>
#include <QScrollBar>
#include <QSignalBlocker>
#include <QTabBar>
#include <QVBoxLayout>

#include "message_preview.hpp"
#include "file_presentation.hpp"
#include "download_tasks.hpp"
#include "voice_presentation.hpp"
#include "message_images.hpp"
#include "message_links.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "icons.hpp"
#include "empty_state.hpp"
#include "smooth_scroll.hpp"

namespace
{

enum media_role
{
    kFilenameRole = preview_role::kMore + 1,
    kSizeRole,
    kDateRole,
    kLinkRole,
    kCategoryRole,
};

QUrl first_link(QString const& text)
{
    auto const links = message_links(text);
    return links.isEmpty() ? QUrl{} : QUrl(links.front().format.anchorHref());
}

QDate sent_date(message_data const& message) { return QDateTime::fromMSecsSinceEpoch(message.timestamp).date(); }

bool date_header(QListWidgetItem const& item) { return item.data(kDateRole).isValid(); }

QString date_label(QDate date) { return QLocale().toString(date, QStringLiteral("yyyy-MM-dd")); }

QListWidgetItem* date_heading(QDate date)
{
    auto* heading = new QListWidgetItem;
    heading->setFlags(Qt::NoItemFlags);
    heading->setData(kCategoryRole, int(chat::message_category::kImages));
    auto const label = date_label(date);
    heading->setData(kDateRole, label);
    heading->setText(label);
    heading->setData(Qt::AccessibleTextRole, label);
    return heading;
}

int tile_side(int width)
{
    auto const columns = std::max(1, (width + 24) / 126);
    return std::max(1, width / columns);
}

class history_media_delegate final : public QStyledItemDelegate
{
   public:
    history_media_delegate(QListWidget& list, message_images* images, download_tasks* downloads)
        : QStyledItemDelegate(&list), list_(list), images_(images), downloads_(downloads)
    {
    }

    QSize sizeHint(QStyleOptionViewItem const&, QModelIndex const& index) const override
    {
        switch (index.data(kCategoryRole).toInt())
        {
            case int(chat::message_category::kImages):
            {
                auto const gutter = list_.style()->pixelMetric(QStyle::PM_ScrollBarExtent, nullptr, &list_) + 4;
                auto const width = std::max(1, list_.viewport()->width() - gutter);
                return index.data(kDateRole).isValid() ? QSize(width, 38) : QSize(tile_side(width), tile_side(width));
            }
            case int(chat::message_category::kFiles):
                return {0, chat_theme::metrics().list.file_row_height + 8};
            default:
                return {0, 72};
        }
    }

    void paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const override
    {
        auto const category = static_cast<chat::message_category>(index.data(kCategoryRole).toInt());
        painter->save();
        auto const selected = option.state & QStyle::State_Selected;
        if (selected || option.state & QStyle::State_MouseOver)
        {
            painter->fillRect(option.rect, themed(selected ? "selected" : "canvas_hover"));
        }
        if (category == chat::message_category::kImages)
        {
            if (const auto date = index.data(kDateRole); date.isValid())
            {
                auto font = option.font;
                font.setWeight(QFont::DemiBold);
                painter->setFont(font);
                painter->setPen(themed("text_secondary"));
                painter->drawText(option.rect.adjusted(6, 0, -6, 0), Qt::AlignVCenter, date.toString());
                painter->restore();
                return;
            }
            const QRect tile = option.rect.adjusted(2, 2, -2, -2);
            painter->fillRect(tile, themed("subtle"));
            auto const image = images_ ? images_->image(index.data(preview_role::kMessage).toLongLong()) : QPixmap{};
            if (image.isNull())
            {
                svg_icon(u"image", themed("text_muted"), {24, 24}).paint(painter, {tile.center() - QPoint(12, 12), QSize(24, 24)});
            }
            else
            {
                auto const source = tile.size().scaled(image.size(), Qt::KeepAspectRatio);
                QRect crop(QPoint{}, source);
                crop.moveCenter(image.rect().center());
                painter->setRenderHint(QPainter::SmoothPixmapTransform);
                painter->drawPixmap(tile, image, crop);
            }
            if (selected || option.state.testFlag(QStyle::State_HasFocus))
            {
                painter->setPen(QPen(themed("focus"), 2));
                painter->setBrush(Qt::NoBrush);
                painter->drawRect(tile.adjusted(1, 1, -1, -1));
            }
        }
        else if (category == chat::message_category::kFiles)
        {
            auto const transfer =
                downloads_
                    ? downloads_->transfer({index.data(preview_role::kConversation).toLongLong(), index.data(preview_role::kMessage).toLongLong()})
                    : file_transfer{file_action::kDownload, {}};
            auto details = transfer.status.isEmpty() ? file_size(index.data(kSizeRole).toLongLong()) : transfer.status;
            details += QStringLiteral(" · ") + index.data(preview_role::kSender).toString() + QStringLiteral(" · ") +
                       index.data(preview_role::kTime).toString();
            paint_file_row(*painter, option.rect.adjusted(10, 4, -10, -4), option.font, index.data(kFilenameRole).toString(), details, transfer);
        }
        else
        {
            auto const url = index.data(kLinkRole).toUrl();
            auto const icon = QRect(option.rect.left() + 10, option.rect.center().y() - 21, 42, 42);
            painter->setRenderHint(QPainter::Antialiasing);
            painter->setPen(Qt::NoPen);
            painter->setBrush(themed("subtle"));
            painter->drawRoundedRect(icon, 10, 10);
            svg_icon(u"link", themed("text_secondary"), {22, 22}).paint(painter, {icon.center() - QPoint(11, 11), QSize(22, 22)});
            auto const rect = option.rect.adjusted(62, 7, -10, -6);
            auto font = option.font;
            font.setWeight(QFont::DemiBold);
            painter->setFont(font);
            painter->setPen(themed("text"));
            auto const host = url.host().isEmpty() ? QStringLiteral("链接") : url.host();
            painter->drawText(
                QRect(rect.topLeft(), QSize(rect.width(), 20)), Qt::AlignVCenter, QFontMetrics(font).elidedText(host, Qt::ElideRight, rect.width()));
            font.setWeight(QFont::Normal);
            painter->setFont(font);
            painter->setPen(themed("link"));
            painter->drawText(QRect(rect.topLeft() + QPoint(0, 20), QSize(rect.width(), 18)),
                              Qt::AlignVCenter,
                              QFontMetrics(font).elidedText(url.toDisplayString(), Qt::ElideMiddle, rect.width()));
            painter->setPen(themed("text_secondary"));
            auto const source = index.data(preview_role::kSender).toString() + QStringLiteral(" · ") + index.data(preview_role::kTime).toString();
            painter->drawText(QRect(rect.topLeft() + QPoint(0, 39), QSize(rect.width(), 18)),
                              Qt::AlignVCenter,
                              QFontMetrics(font).elidedText(source, Qt::ElideRight, rect.width()));
        }
        painter->restore();
    }

   private:
    QListWidget& list_;
    message_images* images_;
    download_tasks* downloads_;
};

QString content_text(message_data const& message)
{
    if (message.attachment && message.attachment->voice)
    {
        return voice_label(message.attachment->voice->duration_ms);
    }
    if (message.attachment)
    {
        auto const image = message.attachment->media_type.startsWith(QStringLiteral("image/"));
        return (image ? QStringLiteral("[图片] ") : QStringLiteral("[文件] ")) + message.attachment->filename +
               (image ? QString{} : QStringLiteral(" · ") + file_size(message.attachment->size)) +
               (message.caption.isEmpty() ? QString{} : QStringLiteral(" · ") + message.caption.simplified());
    }
    return message.text.simplified();
}

bool supersedes(message_data const& change, message_data const& old) { return !old.deleted && (change.deleted || change.edited_at > old.edited_at); }

}

chat_history_dialog::chat_history_dialog(
    qint64 conversation, QString const& title, QWidget* parent, message_images* images, download_tasks* downloads)
    : QDialog(parent), conversation_(conversation), images_(images), downloads_(downloads)
{
    setObjectName(QStringLiteral("chatHistoryDialog"));
    setWindowTitle(QStringLiteral("共享内容 · %1").arg(title));
    resize(chat_theme::metrics().dialog.wide_width, 640);
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this);
    layout->setContentsMargins(chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);
    tabs_ = new QTabBar(this);
    tabs_->setObjectName(QStringLiteral("historyTabs"));
    tabs_->setDrawBase(false);
    tabs_->setExpanding(false);
    for (auto const* name : {"图片", "文件", "链接"})
    {
        tabs_->addTab(QString::fromUtf8(name));
    }
    layout->addWidget(tabs_);
    status_ = new QLabel(this);
    status_->setObjectName(QStringLiteral("historyStatus"));
    status_->setWordWrap(true);
    status_->hide();
    layout->addWidget(status_);
    list_ = new QListWidget(this);
    list_->setObjectName(QStringLiteral("historyList"));
    list_->setAccessibleName(QStringLiteral("共享内容"));
    list_->setItemDelegate(new history_media_delegate(*list_, images_, downloads_));
    list_->setMouseTracking(true);
    list_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    smooth_scroll::attach(*list_);
    list_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    list_->viewport()->installEventFilter(this);
    if (images_)
    {
        connect(images_, &message_images::changed, list_->viewport(), qOverload<>(&QWidget::update));
    }
    if (downloads_)
    {
        connect(downloads_,
                &download_tasks::changed,
                this,
                [this](QList<download_source> const& sources)
                {
                    if (sources.isEmpty() || std::ranges::any_of(sources, [this](auto const& src) { return src.conversation == conversation_; }))
                    {
                        list_->viewport()->update();
                    }
                });
    }
    list_->setFrameShape(QFrame::NoFrame);
    list_->setUniformItemSizes(true);
    connect(&theme_manager::instance(), &theme_manager::changed, this, [this] { list_->viewport()->update(); });
    list_->setContextMenuPolicy(Qt::CustomContextMenu);
    layout->addWidget(list_, 1);
    empty_ = new empty_state(*list_->viewport(), QStringLiteral("historyEmpty"));
    more_ = new QPushButton(QStringLiteral("加载更早的记录"), this);
    more_->setObjectName(QStringLiteral("historyMoreButton"));
    more_->hide();
    layout->addWidget(more_, 0, Qt::AlignHCenter);

    connect(tabs_, &QTabBar::currentChanged, this, [this] { reload(); });
    connect(more_, &QPushButton::clicked, this, [this] { request_more(); });
    connect(list_->verticalScrollBar(),
            &QScrollBar::valueChanged,
            this,
            [this](int value)
            {
                observe_visible_images();
                if (value == list_->verticalScrollBar()->maximum() && value > 0)
                {
                    request_more();
                }
            });
    connect(list_, &QListWidget::itemActivated, this, [this](QListWidgetItem* item) { activate(*item); });
    connect(
        list_,
        &QListWidget::itemClicked,
        this,
        [this](QListWidgetItem* item)
        {
            if (current_category() == category::kImages && !list_->style()->styleHint(QStyle::SH_ItemView_ActivateItemOnSingleClick, nullptr, list_))
            {
                activate(*item);
            }
        });
    connect(list_, &QListWidget::customContextMenuRequested, this, [this](QPoint position) { show_menu(position); });
    tabs_->setFocus(Qt::OtherFocusReason);
    update_status();
}

chat_history_dialog::category chat_history_dialog::current_category() const { return static_cast<category>(tabs_->currentIndex() + 1); }

void chat_history_dialog::start(category initial)
{
    auto const index = std::max(0, int(initial) - 1);
    if (index == tabs_->currentIndex())
    {
        reload();
    }
    else
    {
        tabs_->setCurrentIndex(index);
    }
}

bool chat_history_dialog::eventFilter(QObject* watched, QEvent* event)
{
    if (watched == list_->viewport() && (event->type() == QEvent::Show || event->type() == QEvent::Resize))
    {
        QTimer::singleShot(0,
                           this,
                           [this]
                           {
                               if (current_category() == category::kImages)
                               {
                                   list_->doItemsLayout();
                                   observe_visible_images();
                               }
                           });
    }
    return QDialog::eventFilter(watched, event);
}

void chat_history_dialog::observe_visible_images()
{
    if (!images_ || current_category() != category::kImages || !list_->isVisible())
    {
        return;
    }
    for (int i = 0; i < list_->count(); ++i)
    {
        auto const* item = list_->item(i);
        if (!date_header(*item) && list_->viewport()->rect().intersects(list_->visualItemRect(item)))
        {
            images_->observe(conversation_, item->data(preview_role::kMessage).toLongLong());
        }
    }
}

void chat_history_dialog::set_row(QListWidgetItem& item, message_data const& message)
{
    chat::message_search_hit const hit{message.conversation, message.id, message.from, message.timestamp, {}, message.username.toStdString(), {}};
    set_message_preview(item, hit, content_text(message));
    auto const kind = current_category();
    item.setData(kCategoryRole, int(kind));
    if (message.attachment)
    {
        item.setData(kFilenameRole, message.attachment->filename);
        item.setData(kSizeRole, message.attachment->size);
        item.setToolTip(message.attachment->filename);
    }
    if (kind == category::kLinks)
    {
        item.setData(kLinkRole, first_link(message.text));
    }
}

void chat_history_dialog::activate(QListWidgetItem const& item)
{
    auto const id = item.data(preview_role::kMessage).toLongLong();
    if (!id)
    {
        return;
    }
    auto const filename = item.data(kFilenameRole).toString();
    switch (static_cast<category>(item.data(kCategoryRole).toInt()))
    {
        case category::kImages:
            emit image_requested(id, filename);
            break;
        case category::kFiles:
            if (downloads_ && !downloads_->activate({conversation_, id}, this))
            {
                downloads_->save({conversation_, id}, filename, this);
            }
            break;
        case category::kLinks:
            if (auto const url = item.data(kLinkRole).toUrl(); !url.isEmpty())
            {
                QDesktopServices::openUrl(url);
            }
            else
            {
                emit message_activated(id);
            }
            break;
        default:
            emit message_activated(id);
            break;
    }
}

void chat_history_dialog::interrupt_loading()
{
    if (!loading_)
    {
        return;
    }
    loading_ = false;
    page_updates_.clear();
    status_->setText(QStringLiteral("连接已断开，恢复后可重新加载。"));
    status_->show();
    more_->setText(QStringLiteral("重新加载"));
    more_->setVisible(has_more_);
    update_empty();
}

void chat_history_dialog::reload()
{
    messages_.clear();
    arrivals_.clear();
    before_ = 0;
    has_more_ = true;
    loading_ = false;
    list_->clear();
    bool const images = current_category() == category::kImages;
    list_->setViewMode(images ? QListView::IconMode : QListView::ListMode);
    list_->setMovement(QListView::Static);
    list_->setResizeMode(QListView::Adjust);
    list_->setFlow(images ? QListView::LeftToRight : QListView::TopToBottom);
    list_->setWrapping(images);
    list_->setUniformItemSizes(!images);
    list_->setGridSize({});
    request_more();
}

void chat_history_dialog::request_more()
{
    if (loading_ || !has_more_)
    {
        return;
    }
    loading_ = true;
    page_updates_.clear();
    more_->setText(QStringLiteral("加载更早的记录"));
    update_status();
    emit history_requested(current_category(), before_);
}

void chat_history_dialog::set_history(qint64 conversation, QList<message_data> messages, bool has_more, QString const& error)
{
    if (conversation != conversation_ || !loading_)
    {
        return;
    }
    loading_ = false;
    if (!error.isEmpty())
    {
        page_updates_.clear();
        status_->setText(error);
        status_->show();
        more_->setText(QStringLiteral("重新加载"));
        more_->show();
        update_empty();
        return;
    }
    add_messages(std::move(messages), has_more);
    auto arrivals = std::exchange(arrivals_, {});
    std::ranges::sort(arrivals, {}, &message_data::id);
    for (auto& message : arrivals)
    {
        add_message(std::move(message));
    }
}

void chat_history_dialog::add_message(message_data message)
{
    if (message.conversation != conversation_ || !matches(message) || std::ranges::contains(messages_, message.id, &message_data::id))
    {
        return;
    }
    if (loading_ && !before_)
    {
        arrivals_.push_back(std::move(message));
        return;
    }
    insert_newest(std::move(message));
}

void chat_history_dialog::insert_newest(message_data message)
{
    if (messages_.isEmpty() ? has_more_ : message.id < messages_.front().id)
    {
        return;
    }
    int row = 0;
    if (current_category() == category::kImages)
    {
        auto const* top = list_->item(0);
        if (!top || !date_header(*top) || top->data(kDateRole).toString() != date_label(sent_date(message)))
        {
            list_->insertItem(0, date_heading(sent_date(message)));
        }
        row = 1;
    }
    auto* item = new QListWidgetItem;
    list_->insertItem(row, item);
    set_row(*item, message);
    messages_.prepend(std::move(message));
    update_empty();
    QTimer::singleShot(0, this, &chat_history_dialog::observe_visible_images);
}

void chat_history_dialog::add_messages(QList<message_data> messages, bool has_more)
{
    std::ranges::sort(messages, [](auto const& a, auto const& b) { return a.id > b.id; });
    auto const boundary = before_;
    if (!messages.isEmpty())
    {
        before_ = messages.back().id;
    }
    has_more_ = has_more && !messages.isEmpty();
    for (auto& message : messages)
    {
        if (boundary && message.id >= boundary)
        {
            continue;
        }
        auto const edited = page_updates_.constFind(message.id);
        if (edited != page_updates_.cend() && (edited->deleted || supersedes(*edited, message)))
        {
            if (!matches(*edited))
            {
                continue;
            }
            message = *edited;
        }
        if (std::ranges::contains(messages_, message.id, &message_data::id))
        {
            continue;
        }
        if (current_category() == category::kImages && (messages_.isEmpty() || sent_date(messages_.last()) != sent_date(message)))
        {
            list_->addItem(date_heading(sent_date(message)));
        }
        set_row(*new QListWidgetItem(list_), message);
        messages_.push_back(std::move(message));
    }
    page_updates_.clear();
    update_status();
    QTimer::singleShot(0, this, &chat_history_dialog::observe_visible_images);
}

bool chat_history_dialog::matches(message_data const& message) const
{
    if (message.deleted)
    {
        return false;
    }
    auto const kind = current_category();
    auto const image = message.attachment && message.attachment->media_type.startsWith(QStringLiteral("image/"));
    auto const file = message.attachment && !image && !message.attachment->voice;
    if ((kind == category::kImages && !image) || (kind == category::kFiles && !file) ||
        (kind == category::kLinks && !message.text.contains(QStringLiteral("http://")) && !message.text.contains(QStringLiteral("https://"))))
    {
        return false;
    }
    return true;
}

void chat_history_dialog::update_message(qint64 conversation, message_data message, QString const& error)
{
    if (conversation != conversation_ || !error.isEmpty() || message.acknowledgement_only)
    {
        return;
    }
    auto found = std::ranges::find(messages_, message.id, &message_data::id);
    if (found == messages_.end())
    {
        if (loading_ && (!before_ || message.id < before_))
        {
            auto const old = page_updates_.constFind(message.id);
            if (old == page_updates_.cend() || supersedes(message, *old))
            {
                auto const id = message.id;
                page_updates_.insert(id, std::move(message));
            }
        }
        else
        {
            add_message(std::move(message));
        }
        return;
    }
    if (!supersedes(message, *found))
    {
        return;
    }
    auto* item = item_for_message(message.id);
    if (matches(message))
    {
        *found = std::move(message);
        set_row(*item, *found);
    }
    else
    {
        messages_.erase(found);
        QSignalBlocker const blocker(list_->verticalScrollBar());
        auto const row = list_->row(item);
        delete list_->takeItem(row);
        if (auto const* heading = list_->item(row - 1); heading && date_header(*heading))
        {
            auto const* next = list_->item(row);
            if (!next || date_header(*next))
            {
                delete list_->takeItem(row - 1);
            }
        }
        if (loading_)
        {
            update_status();
        }
        update_empty();
    }
}

void chat_history_dialog::update_status()
{
    status_->clear();
    status_->hide();
    more_->setVisible(has_more_ && !loading_);
    update_empty();
}

void chat_history_dialog::update_empty()
{
    if (loading_ && list_->count() == 0)
    {
        empty_->set_loading(QStringLiteral("正在加载…"));
        return;
    }
    if (loading_ || !messages_.isEmpty() || status_->isVisible())
    {
        empty_->set_message();
        return;
    }
    switch (current_category())
    {
        case category::kImages:
            empty_->set_message(QStringLiteral("暂无图片"), u"image");
            break;
        case category::kFiles:
            empty_->set_message(QStringLiteral("暂无文件"), u"file");
            break;
        default:
            empty_->set_message(QStringLiteral("暂无链接"), u"link");
            break;
    }
}

QListWidgetItem* chat_history_dialog::item_for_message(qint64 id) const
{
    for (int row = 0; row < list_->count(); ++row)
    {
        auto* item = list_->item(row);
        if (item->data(preview_role::kMessage).toLongLong() == id)
        {
            return item;
        }
    }
    return nullptr;
}

void chat_history_dialog::show_menu(QPoint position)
{
    auto* item = list_->itemAt(position);
    if (!item || date_header(*item))
    {
        return;
    }
    list_->setCurrentItem(item);
    auto const id = item->data(preview_role::kMessage).toLongLong();
    auto const found = std::ranges::find(messages_, id, &message_data::id);
    QMenu menu(this);
    connect(this, &QDialog::finished, &menu, &QMenu::close);
    auto const category = static_cast<chat_history_dialog::category>(item->data(kCategoryRole).toInt());
    auto const url = item->data(kLinkRole).toUrl();
    auto* open = !url.isEmpty()                  ? menu.addAction(QStringLiteral("打开链接"))
                 : category == category::kImages ? menu.addAction(QStringLiteral("查看图片"))
                                                 : nullptr;
    auto* copy_link = !url.isEmpty() ? menu.addAction(QStringLiteral("复制链接")) : nullptr;
    auto* save = (category == category::kImages || category == category::kFiles) && downloads_ ? menu.addAction(QStringLiteral("另存为")) : nullptr;
    auto* save_open = category == category::kFiles && downloads_ ? menu.addAction(QStringLiteral("保存并打开")) : nullptr;
    if (save)
    {
        downloads_->add_actions(menu, {conversation_, id});
    }
    auto* locate = menu.addAction(QStringLiteral("定位到聊天位置"));
    auto* copy = found != messages_.end() && !found->text.isEmpty() ? menu.addAction(QStringLiteral("复制")) : nullptr;
    auto* chosen = menu.exec(list_->viewport()->mapToGlobal(position));
    auto const current = std::ranges::find(messages_, id, &message_data::id);
    if (current == messages_.end() || current->deleted)
    {
        return;
    }
    if (chosen == locate)
    {
        emit message_activated(id);
    }
    else if (open && chosen == open)
    {
        if (auto* current_item = item_for_message(id))
        {
            activate(*current_item);
        }
    }
    else if (copy_link && chosen == copy_link)
    {
        QGuiApplication::clipboard()->setText(first_link(current->text).toString(QUrl::FullyEncoded));
    }
    else if (chosen && (chosen == save || chosen == save_open) && current->attachment)
    {
        downloads_->save({conversation_, id}, current->attachment->filename, this, chosen == save_open);
    }
    else if (copy && chosen == copy)
    {
        QGuiApplication::clipboard()->setText(current->text);
    }
}
