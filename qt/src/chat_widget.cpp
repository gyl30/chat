#include "chat_widget.hpp"
#include "forward_dialog.hpp"
#include "natural_order.hpp"
#include "sidebar_search.hpp"
#include "sidebar_header.hpp"
#include "join_group_dialog.hpp"
#include "contacts_panel.hpp"
#include "blocked_users.hpp"
#include "toast.hpp"
#include "request_banner.hpp"
#include "groups_panel.hpp"
#include "message_composer.hpp"
#include "reading_navigator.hpp"
#include "conversation_list.hpp"
#include "profile_dialog.hpp"
#include "edit_message_dialog.hpp"
#include "read_details_dialog.hpp"
#include "message_selection_bar.hpp"
#include "chat_header.hpp"
#include "pinned_message_bar.hpp"
#include "outgoing_queue.hpp"
#include "friend_list_model.hpp"
#include "download_tasks.hpp"
#include "diagnostic_log.hpp"
#include "message_card.hpp"
#include "theme_manager.hpp"
#include <chat/text.hpp>

#include <utility>
#include <iterator>
#include <limits>
#include <algorithm>

#include <QAbstractItemView>
#include <QApplication>
#include <QAction>
#include <QClipboard>
#include <QDesktopServices>
#include <QGridLayout>
#include <QComboBox>
#include <QColor>
#include <QDialog>
#include <QDialogButtonBox>
#include <QDropEvent>
#include <QMimeData>
#include <QSettings>
#include <QDrag>
#include <QMouseEvent>
#include <QUrl>
#include <QFile>
#include <QFileDialog>
#include <QFileInfo>
#include <QFocusEvent>
#include <QListWidget>
#include <QFrame>
#include <QHBoxLayout>
#include <QGuiApplication>
#include <QIcon>
#include <QLabel>
#include <QKeyEvent>
#include <QKeySequence>
#include <QImageReader>
#include <QLineEdit>
#include <QListView>
#include <QMessageBox>
#include <QMenu>
#include <QInputDialog>
#include <QModelIndex>
#include <QPushButton>
#include <QPlainTextEdit>
#include <QScopedValueRollback>
#include <QScrollBar>
#include <QScrollArea>
#include <QSize>
#include <QSizePolicy>
#include <QSignalBlocker>
#include <QPointer>
#include <QShortcut>
#include <QStackedWidget>
#include <QTabWidget>
#include <QStyle>
#include <QTimer>
#include <QTextDocument>
#include <QToolButton>
#include <QVBoxLayout>
#include <chat/attachment.hpp>
#include <chat/client.hpp>
#include <chat/reaction.hpp>

#include "clipboard_image.hpp"
#include "screen_capture.hpp"
#include "avatar.hpp"
#include "conversation_delegate.hpp"
#include "conversation_model.hpp"
#include "create_group_dialog.hpp"
#include "emoji_text.hpp"
#include "icons.hpp"
#include "message_delegate.hpp"
#include "message_list_view.hpp"
#include "message_model.hpp"
#include "presence.hpp"
#include "profile_controls.hpp"
#include "profile_media.hpp"
#include "client_bridge.hpp"
#include "empty_state.hpp"
#include "loading_indicator.hpp"
#include "navigation_drawer.hpp"
#include "popup_layer.hpp"
#include "theme.hpp"
#include "tool_tips.hpp"
#include "user_delegate.hpp"
#include "user_model.hpp"
#include "smooth_scroll.hpp"

namespace
{
QFrame* make_separator(QWidget* parent)
{
    auto* separator = new QFrame(parent);
    separator->setObjectName(QStringLiteral("separator"));
    separator->setFrameShape(QFrame::VLine);
    separator->setFixedWidth(1);
    return separator;
}

}

chat_widget::chat_widget(voice_input voice, QWidget* parent) : QWidget(parent), avatars_(this), recorder_(std::move(voice))
{
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);

    auto* conversation_panel = create_sidebar();
    timeline_ = create_chat_panel();
    connect(conversation_list_, &conversation_list::menu_created, reading_, &reading_navigator::resume_after_menu);
    reading_->resume_after_menu(*header_bar_->add_menu());
    layout->addWidget(conversation_panel);
    layout->addWidget(make_separator(this));
    layout->addWidget(timeline_, 1);
    connect_chat_controls();
    connect_contacts();
    connect_composer();
}

void chat_widget::connect_composer()
{
    composer_->set_scroll_target(*messages_view_);
    connect(composer_, &message_composer::edit_last_requested, this, &chat_widget::edit_last_message);
    auto adjacent = [this](QList<QKeySequence> const& keys, int step)
    {
        auto* shortcut = new QShortcut(this);
        shortcut->setKeys(keys);
        shortcut->setContext(Qt::WidgetWithChildrenShortcut);
        connect(shortcut,
                &QShortcut::activated,
                this,
                [this, step]
                {
                    if (!drawer_->isVisible())
                    {
                        conversation_list_->choose_adjacent(active_conversation_, step);
                    }
                });
    };
    adjacent({QKeySequence(Qt::CTRL | Qt::Key_Tab), QKeySequence(Qt::ALT | Qt::Key_Down)}, 1);
    adjacent({QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Tab), QKeySequence(Qt::ALT | Qt::Key_Up)}, -1);
    composer_->set_focus_proxy_for(reading_->button());
    for (auto* target : composer_->drop_targets())
    {
        target->installEventFilter(this);
    }
    connect(composer_, &message_composer::attachment_requested, this, &chat_widget::choose_attachment);
    connect(composer_, &message_composer::files_pasted, this, [this](QStringList const& paths) { send_files(active_conversation_, paths); });
    connect(composer_, &message_composer::images_send_requested, this, &chat_widget::send_images);
    connect(composer_,
            &message_composer::voice_send_requested,
            this,
            [this](qint64 conversation, qint64 client_id, QString const& path, voice_data const& voice)
            { send_voice(conversation, client_id, path, voice); });
    connect(&voices_, &voice_player::failed, this, &chat_widget::show_error);
    connect(composer_, &message_composer::status, this, &chat_widget::set_message_status);
    connect(composer_, &message_composer::notice, this, &chat_widget::show_error);
    connect(composer_, &message_composer::screenshot_requested, this, &chat_widget::take_screenshot);
    connect(composer_,
            &message_composer::text_saved,
            this,
            [this](qint64 conversation)
            {
                if (conversation == active_conversation_)
                {
                    reading_->return_to_latest();
                }
            });
    connect(composer_, &message_composer::popup_closed, this, [this] { QTimer::singleShot(0, reading_, &reading_navigator::mark_visible); });
}

bool chat_widget::can_send() const { return composer_->can_send(); }

void chat_widget::take_screenshot()
{
    if (findChild<screen_capture*>(QString(), Qt::FindDirectChildrenOnly))
    {
        return;
    }
    auto* capture = new screen_capture(this);
    auto const visit = conversation_visit_;
    connect(capture,
            &screen_capture::captured,
            this,
            [this, visit](QImage const& image)
            {
                if (visit == conversation_visit_ && active_conversation_ > 0)
                {
                    composer_->add_image(image);
                    return;
                }
                QGuiApplication::clipboard()->setImage(image);
                show_info(QStringLiteral("会话已变化，截图已复制到剪贴板"));
            });
    connect(
        capture, &screen_capture::failed, this, [this] { show_error(QStringLiteral("当前桌面未能提供截图，可使用系统截图后在输入框中粘贴图片")); });
    connect(capture, &screen_capture::closed, capture, &QObject::deleteLater);
    capture->start();
}

void chat_widget::connect_contacts()
{
    connect(contacts_,
            &contacts_panel::changed,
            this,
            [this]
            {
                update_request_banner();
                composer_->update_state();
                request_banner_->set_requests(contacts_->incoming_requests());
            });
    connect(request_banner_,
            &request_banner::details_requested,
            this,
            [this](qint64 user, QString const& username) { show_user_details(user, username); });
    connect(request_banner_, &request_banner::join_requests_requested, groups_, &groups_panel::show_requests);
    connect(contacts_,
            &contacts_panel::contacts_updated,
            this,
            [this]
            {
                if (active_conversation_ > 0 && active_kind_ == chat::conversation_kind::kDirect && !contacts_->is_contact(active_peer_))
                {
                    leave_conversation(active_conversation_);
                }
                for (auto it = presence_.begin(); it != presence_.end();)
                {
                    if (contacts_->is_contact(it.key()))
                    {
                        contacts_->set_presence(it->user, it->online);
                        ++it;
                        continue;
                    }
                    conversations_->set_online(it.key(), false);
                    it = presence_.erase(it);
                }
            });
    connect(contacts_, &contacts_panel::contact_renamed, this, &chat_widget::update_author);
    connect(contacts_, &contacts_panel::contact_removed, this, &chat_widget::profile_requested);
    connect(contacts_, &contacts_panel::failed, this, &chat_widget::show_error);
    connect(contacts_, &contacts_panel::informed, this, &chat_widget::show_info);
    connect(contacts_, &contacts_panel::chat_requested, this, &chat_widget::open_chat);
    connect(contacts_, &contacts_panel::remove_requested, this, &chat_widget::contact_remove_requested);
    connect(groups_, &groups_panel::conversation_requested, this, &chat_widget::open_conversation);
    connect(groups_,
            &groups_panel::members_requested,
            this,
            [this](qint64 conversation, QString title, bool requests)
            { emit members_requested(conversation, self_user_, std::move(title), requests); });
    connect(groups_, &groups_panel::create_requested, this, [this] { create_group(); });
    connect(groups_, &groups_panel::join_requested, this, &chat_widget::join_group);
    connect(groups_, &groups_panel::failed, this, &chat_widget::show_error);
    connect(groups_, &groups_panel::user_requested, this, [this](qint64 user, QString const& username) { show_user_details(user, username); });
    connect(contacts_,
            &contacts_panel::user_details_requested,
            this,
            [this](qint64 user, QString const& username) { show_user_details(user, username); });
}

void chat_widget::resizeEvent(QResizeEvent* event)
{
    QWidget::resizeEvent(event);
    layout_poll_results();
}

QWidget* chat_widget::create_sidebar()
{
    auto* conversation_panel = new QFrame(this);
    conversation_panel->setObjectName(QStringLiteral("conversationPanel"));
    conversation_panel->setFixedWidth(chat_theme::metrics().sidebar.width);
    auto* panel_layout = new QVBoxLayout(conversation_panel);
    panel_layout->setContentsMargins(0, 0, 0, 0);
    panel_layout->setSpacing(0);
    auto* home = new QWidget(conversation_panel);
    home->setObjectName(QStringLiteral("sidebarHome"));
    panel_layout->addWidget(home);
    auto* conversation_layout = new QVBoxLayout(home);
    conversation_layout->setContentsMargins(0, 0, 0, 0);
    conversation_layout->setSpacing(0);

    header_bar_ = new sidebar_header(home);
    auto* header = header_bar_;
    conversation_layout->addWidget(header);
    auto* search_messages = new QAction(QStringLiteral("全局消息搜索"), this);
    search_messages->setObjectName(QStringLiteral("globalSearchAction"));
    search_messages->setEnabled(connection_available_);
    connect(search_messages,
            &QAction::triggered,
            this,
            [this]
            {
                if (sidebar_search_)
                {
                    sidebar_search_->clear_scope();
                }
                header_bar_->search().setFocus(Qt::ShortcutFocusReason);
                header_bar_->search().selectAll();
            });
    search_messages->setShortcut(QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_F));
    search_messages->setShortcutContext(Qt::WidgetWithChildrenShortcut);
    addAction(search_messages);
    global_search_action_ = search_messages;
    message_search_action_ = new QAction(QStringLiteral("当前会话搜索"), this);
    message_search_action_->setObjectName(QStringLiteral("messageSearchAction"));
    message_search_action_->setShortcut(QKeySequence::Find);
    message_search_action_->setToolTip(shortcut_tool_tip(QStringLiteral("当前会话搜索"), message_search_action_->shortcut()));
    message_search_action_->setShortcutContext(Qt::WidgetWithChildrenShortcut);
    message_search_action_->setEnabled(false);
    addAction(message_search_action_);

    conversations_ = new conversation_model(this, &avatars_);
    conversation_list_ = new conversation_list(*conversations_, home);
    contacts_ = new contacts_panel(*this, avatars_);
    blocks_ = new blocked_users(this);
    groups_ = new groups_panel(*this, avatars_, *conversations_);
    toast_ = new toast(*this);
    request_banner_ = new request_banner(avatars_, home);
    conversation_layout->addWidget(request_banner_);
    conversation_layout->addWidget(conversation_list_, 1);
    connect(header, &sidebar_header::create_group_requested, this, [this] { this->create_group(); });
    connect(header, &sidebar_header::add_friend_requested, this, [this] { contacts_->show_add_dialog(); });
    connect(header, &sidebar_header::channels_requested, this, [this] { show_channels(); });
    connect(header, &sidebar_header::join_group_requested, this, &chat_widget::join_group);
    drawer_ = new navigation_drawer(*this, *conversation_panel);
    connect(header, &sidebar_header::menu_requested, drawer_, &navigation_drawer::open);
    connect(drawer_, &navigation_drawer::account_requested, this, [this] { show_user_details(self_user_, self_username_); });
    connect(drawer_, &navigation_drawer::contacts_requested, this, [this] { contacts_->show(); });
    connect(drawer_, &navigation_drawer::groups_requested, this, [this] { groups_->show(); });
    connect(drawer_, &navigation_drawer::bookmarks_requested, this, [this] { emit profile_bookmarks_requested(this); });
    connect(drawer_, &navigation_drawer::settings_requested, this, &chat_widget::settings_requested);
    connect(conversation_list_, &conversation_list::conversation_chosen, this, &chat_widget::open_conversation);
    connect(conversation_list_, &conversation_list::add_friend_requested, this, [this] { contacts_->show_add_dialog(); });
    connect(conversation_list_, &conversation_list::create_group_requested, this, [this] { create_group(); });
    connect(conversation_list_,
            &conversation_list::avatar_clicked,
            this,
            [this](conversation_data const& item)
            {
                if (item.channel())
                {
                    open_conversation(item);
                    show_channels(item.id);
                }
                else if (item.group())
                {
                    open_conversation(item);
                    emit members_requested(item.id, self_user_, item.username);
                }
                else
                {
                    show_user_details(item.user, item.username);
                }
            });
    connect(conversation_list_, &conversation_list::notice, this, &chat_widget::show_error);
    connect(conversation_list_, &conversation_list::local_content_requested, this, &chat_widget::add_local_content);
    connect(conversation_list_, &conversation_list::notification_level_requested, this, &chat_widget::notification_level_requested);
    connect(conversation_list_, &conversation_list::unread_mark_requested, this, &chat_widget::unread_mark_requested);
    connect(conversation_list_,
            &conversation_list::notification_expired,
            this,
            [this]
            {
                update_request_banner();
                emit notification_expired();
            });
    return conversation_panel;
}

void chat_widget::set_downloads(download_tasks& downloads)
{
    downloads_ = &downloads;
    messages_->set_downloads(downloads);
}
void chat_widget::bind_client(client_bridge& client)
{
    client_ = &client;
    blocks_->bind(client);
    connect(blocks_,
            &blocked_users::changed,
            this,
            [this]
            {
                conversations_->set_blocked_users(blocks_->ids());
                composer_->update_state();
            });
    auto* rooms = findChild<QWidget*>(QStringLiteral("sidebarRooms"));
    auto* layout = qobject_cast<QVBoxLayout*>(rooms->parentWidget()->layout());
    auto* panel = new sidebar_search(client, *this, header_bar_->search(), contacts_->model(), *conversations_, avatars_, rooms->parentWidget());
    sidebar_search_ = panel;
    layout->addWidget(panel);
    auto update = [rooms, panel]
    {
        rooms->setVisible(!panel->active());
        panel->setVisible(panel->active());
    };
    connect(panel, &sidebar_search::active_changed, panel, update);
    update();
    connect(panel,
            &sidebar_search::contact_requested,
            this,
            [this](qint64 user, QString name)
            {
                header_bar_->search().clear();
                open_chat(user, std::move(name));
            });
    connect(panel,
            &sidebar_search::room_requested,
            this,
            [this](qint64 id)
            {
                if (auto room = conversation(id))
                {
                    header_bar_->search().clear();
                    open_conversation(*room);
                }
            });
    connect(panel, &sidebar_search::message_requested, this, &chat_widget::locate_message);
}

void chat_widget::add_local_content(QMenu& menu)
{
    auto listed = [this](qint64 id)
    {
        auto room = conversation(id);
        return room && !room->hidden;
    };
    auto* unavailable_texts = menu.addMenu(QStringLiteral("未显示会话的本地内容"));
    unavailable_texts->setObjectName(QStringLiteral("unavailableLocalMessages"));
    unavailable_texts->clear();
    composer_->add_unlisted_drafts(*unavailable_texts, listed);
    for (auto const& item : outgoing_->items())
    {
        if (!item.path.isEmpty() || (!item.failed && !item.waiting) || listed(item.conversation))
        {
            continue;
        }
        auto* actions = unavailable_texts->addMenu(grapheme_prefix(item.text, 40));
        auto const id = item.client_id;
        actions->addAction(QStringLiteral("会话 #%1").arg(item.conversation))->setEnabled(false);
        if (!item.error.isEmpty())
        {
            actions->addAction(item.error)->setEnabled(false);
        }
        if (item.failed && !item.unavailable)
        {
            auto* retry = actions->addAction(QStringLiteral("重新发送"));
            retry->setEnabled(connection_available_);
            connect(retry, &QAction::triggered, this, [this, id] { emit pending_text_action_requested(id, false); });
        }
        connect(actions->addAction(QStringLiteral("复制")),
                &QAction::triggered,
                this,
                [this, id]
                {
                    if (auto const* found = outgoing_->find(id))
                    {
                        QGuiApplication::clipboard()->setText(found->text);
                    }
                });
        auto* discard = actions->addAction(QStringLiteral("删除待发消息"));
        connect(discard, &QAction::triggered, this, [this, id] { emit pending_text_action_requested(id, true); });
    }
    for (auto const& item : outgoing_->items())
    {
        if (!item.path.isEmpty() && !listed(item.conversation))
        {
            auto* local = unavailable_texts->addMenu(QStringLiteral("会话 #%1 · %2").arg(item.conversation).arg(item.filename));
            add_upload_actions(*local, item.client_id);
        }
    }
    unavailable_texts->menuAction()->setVisible(!unavailable_texts->isEmpty());
}

QWidget* chat_widget::create_chat_panel()
{
    auto* chat_panel = new QFrame(this);
    chat_panel->setObjectName(QStringLiteral("chatPanel"));
    chat_panel->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
    auto* chat_layout = new QVBoxLayout(chat_panel);
    chat_layout->setContentsMargins(0, 0, 0, 0);
    chat_layout->setSpacing(0);

    setup_chat_header(chat_layout);
    setup_message_list(chat_layout);
    composer_ = new message_composer(chat_panel, *conversations_, *messages_, *contacts_, recorder_, [this](qint64 id) { return history_floor(id); });
    chat_layout->addWidget(composer_);
    update_chat_header({});
    return chat_panel;
}

void chat_widget::setup_chat_header(QVBoxLayout* chat_layout)
{
    auto* chat_panel = chat_layout->parentWidget();
    header_ = new chat_header(message_search_action_, chat_panel);
    connect(message_search_action_,
            &QAction::triggered,
            this,
            [this]
            {
                if (sidebar_search_ && active_conversation_ > 0)
                {
                    sidebar_search_->search_in(active_conversation_, active_username_);
                }
            });
    chat_headers_ = new QStackedWidget(chat_panel);
    chat_headers_->addWidget(header_);
    chat_headers_->setFixedHeight(chat_theme::metrics().sidebar.header_height());
    chat_layout->addWidget(chat_headers_);

    connection_status_ = new QToolButton(chat_panel);
    connection_status_->setObjectName(QStringLiteral("connectionStatusButton"));
    connection_status_->setToolButtonStyle(Qt::ToolButtonTextOnly);
    connection_status_->setCursor(Qt::PointingHandCursor);
    connection_status_->hide();
    chat_layout->addWidget(connection_status_, 0, Qt::AlignHCenter);

    pinned_bar_ = new pinned_message_bar(chat_panel);
    chat_layout->addWidget(pinned_bar_);
    connect(pinned_bar_,
            &pinned_message_bar::jump_requested,
            this,
            [this]
            {
                auto const item = conversation(active_conversation_);
                if (item && item->pinned_message.id > 0)
                {
                    reading_->jump_to(item->pinned_message.id);
                }
            });
    connect(pinned_bar_,
            &pinned_message_bar::unpin_requested,
            this,
            [this]
            {
                if (connection_available_ && messages_->can_manage_group())
                {
                    emit group_message_pin_requested(active_conversation_, std::nullopt);
                }
            });

    message_status_ = new QLabel(chat_panel);
    message_status_->setObjectName(QStringLiteral("subtleText"));
    message_status_->setTextFormat(Qt::PlainText);
    message_status_->setAlignment(Qt::AlignCenter);
    message_status_->setContentsMargins(chat_theme::metrics().chat.status_margins);
    message_status_->hide();
    chat_layout->addWidget(message_status_);
    connect(header_,
            &chat_header::title_clicked,
            this,
            [this]
            {
                if (active_conversation_ > 0)
                {
                    if (active_channel())
                    {
                        show_channels(active_conversation_);
                    }
                    else if (active_group())
                    {
                        emit members_requested(active_conversation_, self_user_, active_username_);
                    }
                    else
                    {
                        show_user_details(active_peer_, active_username_);
                    }
                }
            });
    connect(connection_status_,
            &QToolButton::clicked,
            this,
            [this]
            {
                if (connection_status_->isEnabled())
                {
                    emit reconnect_requested();
                }
            });
}

void chat_widget::setup_message_list(QVBoxLayout* chat_layout)
{
    auto* chat_panel = chat_layout->parentWidget();
    messages_ = new message_model(this, &avatars_, &images_);
    messages_->set_voice_player(voices_);
    auto* list = new message_list_view(chat_panel);
    messages_view_ = list;
    auto* hint_layout = new QGridLayout(list->viewport());
    hint_layout->setContentsMargins(0, 0, 0, 0);
    empty_conversation_hint_ = new QLabel(QStringLiteral("选择一个对话开始聊天"), list->viewport());
    empty_conversation_hint_->setObjectName(QStringLiteral("emptyConversationHint"));
    empty_conversation_hint_->setAttribute(Qt::WA_TransparentForMouseEvents);
    empty_conversation_hint_->setAlignment(Qt::AlignCenter);
    hint_layout->addWidget(empty_conversation_hint_, 0, 0, Qt::AlignCenter);
    QPointer<popup_layer> const layer = popup_layer::find(*this);
    reading_ = new reading_navigator(
        *list,
        *messages_,
        *conversations_,
        [this](qint64 id) { return history_floor(id); },
        [this, layer] { return poll_page_ || drawer_->isVisible() || (layer && layer->isVisible()) || (selection_ && selection_->selecting()); },
        this);
    drawer_->installEventFilter(reading_);
    if (layer)
    {
        layer->installEventFilter(reading_);
    }
    connect(reading_, &reading_navigator::history_requested, this, &chat_widget::history_requested);
    connect(reading_, &reading_navigator::read_requested, this, &chat_widget::read_requested);
    connect(reading_, &reading_navigator::status, this, &chat_widget::set_message_status);
    message_loading_ = new loading_indicator(list->viewport());
    hint_layout->addWidget(message_loading_, 0, 0, Qt::AlignCenter);
    connect(reading_,
            &reading_navigator::loading_changed,
            this,
            [this](bool loading)
            {
                if (loading && active_conversation_ > 0)
                {
                    message_loading_->start(QStringLiteral("正在加载消息…"));
                }
                else
                {
                    message_loading_->stop();
                }
            });
    connect(reading_, &reading_navigator::status, this, &chat_widget::update_empty_hint);
    for (auto signal : {&QAbstractItemModel::rowsInserted, &QAbstractItemModel::rowsRemoved})
    {
        connect(messages_, signal, this, &chat_widget::update_empty_hint);
    }
    connect(messages_, &QAbstractItemModel::modelReset, this, &chat_widget::update_empty_hint);
    connect(reading_, &reading_navigator::scrolled, this, &chat_widget::load_visible_images);
    connect(reading_, &reading_navigator::page_merged, this, &chat_widget::show_outgoing);
    outgoing_ = new outgoing_queue(this);
    connect(outgoing_,
            &outgoing_queue::changed,
            this,
            [this](qint64 conversation)
            {
                if (conversation == 0 || conversation == active_conversation_)
                {
                    show_outgoing();
                }
            });
    connect(outgoing_, &outgoing_queue::interrupt_requested, this, &chat_widget::attachment_interrupt_requested);
    messages_view_->setMouseTracking(true);
    messages_view_->setObjectName(QStringLiteral("messageList"));
    messages_view_->setAccessibleName(QStringLiteral("消息记录"));
    connect(messages_, &QAbstractItemModel::modelReset, this, [this] { QTimer::singleShot(0, messages_view_, [this] { load_visible_images(); }); });
    connect(messages_, &QAbstractItemModel::rowsInserted, this, [this] { QTimer::singleShot(0, messages_view_, [this] { load_visible_images(); }); });
    messages_view_->setAcceptDrops(true);
    messages_view_->viewport()->setAcceptDrops(true);
    file_drop_hint_ = new QLabel(QStringLiteral("松开发送文件"), messages_view_->viewport());
    file_drop_hint_->setObjectName(QStringLiteral("fileDropHint"));
    file_drop_hint_->setAutoFillBackground(true);
    file_drop_hint_->setFrameStyle(QFrame::StyledPanel);
    file_drop_hint_->setMargin(8);
    file_drop_hint_->move(12, 12);
    file_drop_hint_->setAttribute(Qt::WA_TransparentForMouseEvents);
    file_drop_hint_->hide();
    messages_view_->viewport()->installEventFilter(this);
    messages_view_->installEventFilter(this);
    messages_view_->setModel(messages_);
    auto* messages_delegate = new message_delegate(messages_view_, nullptr, &avatars_);
    messages_view_->setItemDelegate(messages_delegate);
    messages_view_->setContextMenuPolicy(Qt::CustomContextMenu);
    messages_view_->setSelectionMode(QAbstractItemView::NoSelection);
    messages_view_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    smooth_scroll::attach(*messages_view_);
    messages_view_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    messages_view_->setSpacing(0);
    messages_view_->verticalScrollBar()->setSingleStep(24);
    chat_layout->addWidget(messages_view_, 1);

    selection_ = new message_selection_bar(*list, *messages_, *reading_, chat_headers_);
    chat_headers_->addWidget(selection_);
    connect(selection_,
            &message_selection_bar::selecting_changed,
            chat_headers_,
            [this](bool enabled) { chat_headers_->setCurrentIndex(enabled ? 1 : 0); });
    connect(selection_, &message_selection_bar::forward_requested, this, &chat_widget::choose_forward_target);
    connect(selection_, &message_selection_bar::retract_requested, this, &chat_widget::retract_messages);
    connect(messages_,
            &QAbstractItemModel::dataChanged,
            this,
            [this, messages_delegate](QModelIndex const& first, QModelIndex const& last, QList<int> const& roles)
            {
                const auto selected = messages_delegate->text_index();
                if (selected.isValid() && selected.row() >= first.row() && selected.row() <= last.row() &&
                    (roles.isEmpty() || roles.contains(message_model::kTextRole)))
                {
                    messages_delegate->clear_text_selection();
                    messages_view_->viewport()->update();
                }
            });
    connect(messages_view_, &QListView::customContextMenuRequested, this, &chat_widget::show_message_menu);
    connect(messages_delegate,
            &message_delegate::task_clicked,
            this,
            [this](QPersistentModelIndex index, QString const& command)
            {
                auto const visit = conversation_visit_;
                if (command.startsWith(QStringLiteral("/approve ")) || command.startsWith(QStringLiteral("/reject ")) ||
                    command.startsWith(QStringLiteral("/merge ")))
                {
                    auto const item = conversation(active_conversation_);
                    if (!item || !item->direct() || !item->username.startsWith(QStringLiteral("bot@")) ||
                        index.data(message_model::kFromRole).toLongLong() == self_user_)
                        return;
                }
                auto const id = index.data(message_model::kIdRole).toLongLong();
                auto const text = index.data(message_model::kTextRole);
                if (id > 0 && can_send() && !composer_->saving_text() &&
                    confirm_action(this, QStringLiteral("发送任务指令"), QStringLiteral("在当前会话回复 %1？").arg(command), QStringLiteral("发送")) &&
                    visit == conversation_visit_ && index.isValid() && index.data(message_model::kIdRole).toLongLong() == id &&
                    index.data(message_model::kTextRole) == text && index.data(message_model::kMarkdownRole).toBool() &&
                    !index.data(message_model::kDeletedRole).toBool())
                {
                    composer_->send_preserving_draft(id, command);
                }
            });
    connect(messages_delegate, &message_delegate::reply_clicked, reading_, &reading_navigator::jump_to);
    connect(messages_delegate, &message_delegate::copy_code_requested, this,
            [this](QModelIndex const& index, message_code const& code) { messages_view_->code_copies_.copy(code, *toast_, index); });
    connect(messages_delegate,
            &message_delegate::avatar_clicked,
            this,
            [this](QModelIndex const& index)
            { show_user_details(index.data(message_model::kFromRole).toLongLong(), index.data(message_model::kSenderNameRole).toString()); });
    connect(messages_delegate,
            &message_delegate::vote_clicked,
            this,
            [this](QModelIndex const& ix, qint64 choice)
            {
                if (connection_available_ && !ix.data(message_model::kPollPendingRole).toBool())
                {
                    auto id = ix.data(message_model::kIdRole).toLongLong();
                    auto poll = ix.data(message_model::kPollRole).value<chat::poll_summary>();
                    if (poll.closed || poll.selection || poll.options.empty())
                    {
                        return;
                    }
                    auto mask = ix.data(message_model::kPollDraftRole).toLongLong();
                    if (choice > 0 && choice <= std::ssize(poll.options))
                    {
                        mask = poll.multiple ? mask ^ chat::poll_bit(choice) : chat::poll_bit(choice);
                        messages_->set_poll_draft(id, mask);
                        if (poll.multiple)
                        {
                            return;
                        }
                    }
                    else if (choice != kPollSubmit || !poll.multiple || !mask)
                    {
                        return;
                    }
                    messages_->set_poll_pending(id, true);
                    emit poll_write_requested(active_conversation_, id, mask);
                }
            });
    connect(messages_delegate,
            &message_delegate::content_clicked,
            this,
            [this](QModelIndex const& ix)
            {
                emit content_requested(
                    active_conversation_, ix.data(message_model::kIdRole).toLongLong(), ix.data(message_model::kContentRole).toString());
            });
    connect(messages_delegate,
            &message_delegate::voice_clicked,
            this,
            [this](QModelIndex const& index)
            {
                if (!index.data(message_model::kDeletedRole).toBool())
                {
                    voices_.toggle(active_conversation_, index.data(message_model::kIdRole).toLongLong());
                }
            });
    connect(messages_delegate,
            &message_delegate::attachment_clicked,
            this,
            [this](QModelIndex const& index, bool preview)
            {
                if (!connection_available_ || index.data(message_model::kDeletedRole).toBool())
                {
                    return;
                }
                auto const id = index.data(message_model::kIdRole).toLongLong();
                auto const filename = index.data(message_model::kAttachmentNameRole).toString();
                if (!id)
                {
                    activate_upload(index.data(message_model::kClientIdRole).toLongLong(),
                                    index.data(message_model::kTransferRole).value<file_transfer>().action);
                }
                else if (preview)
                {
                    emit attachment_open_requested(active_conversation_, id, filename, true);
                }
                else if (downloads_)
                {
                    download_source const source{active_conversation_, id};
                    if (!downloads_->activate(source, this))
                    {
                        downloads_->save(source, filename, this);
                    }
                }
            });
    connect(messages_delegate,
            &message_delegate::reaction_clicked,
            this,
            [this](QModelIndex const& index, QString emoji)
            {
                auto const removing = emoji == index.data(message_model::kOwnReactionRole).toString();
                if (connection_available_ && (removing || can_send()) && !index.data(message_model::kDeletedRole).toBool())
                {
                    emit reaction_requested(active_conversation_, index.data(message_model::kIdRole).toLongLong(), removing ? QString{} : emoji);
                }
            });
}

void chat_widget::retract_messages(QList<QPersistentModelIndex> const& rows)
{
    auto room = active_conversation_;
    auto visit = conversation_visit_;
    if (rows.isEmpty() || !connection_available_ ||
        !confirm_action(this,
                        QStringLiteral("撤回所选消息"),
                        QStringLiteral("撤回这 %1 条消息后，所有成员都将看到撤回提示。").arg(rows.size()),
                        QStringLiteral("撤回消息")))
    {
        return;
    }
    if (visit != conversation_visit_ || !connection_available_ ||
        !std::ranges::all_of(rows,
                             [](auto const& ix)
                             { return ix.isValid() && ix.flags().testFlag(Qt::ItemIsSelectable) && ix.data(message_model::kOutgoingRole).toBool(); }))
    {
        return;
    }
    for (auto const& row : rows)
    {
        emit delete_message_requested(room, row.data(message_model::kIdRole).toLongLong());
    }
    selection_->set_selecting(false);
}

bool chat_widget::can_edit(QModelIndex const& index) const
{
    return can_send() && index.data(message_model::kOutgoingRole).toBool() && !index.data(message_model::kDeletedRole).toBool() &&
           index.data(message_model::kContentRole).toString() == QStringLiteral("message") &&
           index.data(message_model::kAttachmentNameRole).toString().isEmpty() && index.data(message_model::kForwardedFromRole).toString().isEmpty();
}

void chat_widget::edit_last_message()
{
    if (active_conversation_ <= 0 || !can_send())
    {
        return;
    }
    for (int row = messages_->rowCount() - 1; row >= 0; --row)
    {
        auto const index = messages_->index(row, 0);
        auto const id = index.data(message_model::kIdRole).toLongLong();
        if (id <= history_floor(active_conversation_) || !index.data(message_model::kOutgoingRole).toBool() ||
            index.data(message_model::kDeletedRole).toBool())
        {
            continue;
        }
        if (can_edit(index))
        {
            edit_message(active_conversation_, QPersistentModelIndex(index));
        }
        return;
    }
}

void chat_widget::reply_on_double_click(QModelIndex const& index)
{
    if (selection_->selecting() || !can_send() || !index.isValid() || index.data(message_model::kIdRole).toLongLong() <= 0 ||
        index.data(message_model::kDeletedRole).toBool() || index.data(message_model::kContentRole).toString() != QStringLiteral("message") ||
        index.data(message_model::kAttachmentTypeRole).toString().startsWith(QStringLiteral("image/")))
    {
        return;
    }
    composer_->reply_to(index.data(message_model::kIdRole).toLongLong());
}

void chat_widget::keyPressEvent(QKeyEvent* event)
{
    if (event->key() == Qt::Key_Escape && event->modifiers() == Qt::NoModifier && active_conversation_ > 0)
    {
        deactivate_conversation();
        header_bar_->search().setFocus();
        event->accept();
        return;
    }
    QWidget::keyPressEvent(event);
}

void chat_widget::edit_message(qint64 conversation, QPersistentModelIndex const& target)
{
    auto const message_id = target.data(message_model::kIdRole).toLongLong();
    auto const visit = conversation_visit_;
    edit_message_dialog dialog(
        target,
        [this, conversation, message_id, visit]
        {
            if (message_id <= history_floor(conversation))
            {
                return QStringLiteral("聊天记录已清空，无法保存此消息。");
            }
            if (visit != conversation_visit_ || !this->conversation(conversation))
            {
                return QStringLiteral("此消息已不在当前可访问的会话中，无法保存。");
            }
            return QString{};
        },
        [this]
        {
            if (can_send())
            {
                return QString{};
            }
            return connection_available_ ? QStringLiteral("当前会话不允许编辑消息。") : QStringLiteral("连接已断开，恢复后可重新保存。");
        },
        this);
    connect(messages_, &QAbstractItemModel::dataChanged, &dialog, &edit_message_dialog::refresh);
    connect(messages_, &QAbstractItemModel::rowsRemoved, &dialog, &edit_message_dialog::refresh);
    connect(messages_, &QAbstractItemModel::modelReset, &dialog, &edit_message_dialog::refresh);
    connect(this, &chat_widget::history_discarded, &dialog, &edit_message_dialog::refresh);
    connect(&dialog,
            &edit_message_dialog::saved,
            this,
            [this, conversation, message_id](QString text) { emit edit_message_requested(conversation, message_id, std::move(text)); });
    dialog.exec();
}

void chat_widget::connect_chat_controls()
{
    connect(this,
            &chat_widget::profile_received,
            this,
            [this](qint64 id, QString const& login, QString const& nickname)
            {
                if (id == self_user_)
                {
                    self_nickname_ = nickname;
                    update_drawer_account();
                }
                messages_->update_member_nickname(id, nickname);
                update_author(id, user_display_name(login, nickname, contacts_->remark(id)));
            });
    connect(&header_bar_->search(), &QLineEdit::textChanged, conversation_list_, &conversation_list::set_query);
    connect(conversations_,
            &QAbstractItemModel::modelReset,
            this,
            &chat_widget::update_request_banner);
    connect(conversations_, &QAbstractItemModel::dataChanged, this, &chat_widget::update_request_banner);
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this](qint64 user)
            {
                if (user == self_user_)
                {
                    update_drawer_account();
                }
                if (user == (active_kind_ != chat::conversation_kind::kDirect ? -active_conversation_ : active_peer_))
                {
                    update_chat_header(active_username_);
                }
            });
    auto* typing_expiry = new QTimer(this);
    typing_expiry->setInterval(500);
    connect(typing_expiry,
            &QTimer::timeout,
            this,
            [this]
            {
                for (auto it = typing_users_.begin(); it != typing_users_.end();)
                {
                    it = it->expiry.hasExpired() ? typing_users_.erase(it) : std::next(it);
                }
                update_chat_status();
            });
    typing_expiry->start();
}

void chat_widget::set_user(QString const& username, qint64 user, QString const& server)
{
    deactivate_conversation();
    header_bar_->search().clear();
    avatars_.clear();
    images_.clear();
    avatar_updating_ = false;
    if (sidebar_search_)
    {
        sidebar_search_->clear_scope();
    }
    self_username_ = username;
    self_user_ = user;
    self_nickname_.clear();
    drawer_->close();
    update_drawer_account();
    auto const folder_settings_key = QStringLiteral("collapsedFolders/%1/%2").arg(QString::fromLatin1(server.toUtf8().toHex())).arg(user);
    conversation_list_->restore_folders(folder_settings_key);
    history_floors_.clear();
    outgoing_->clear();
    composer_->reset(user);
    blocks_->reset();
    reading_->reset(user);
    presence_.clear();
    conversations_->set_conversations({});
    conversation_list_->set_status(QStringLiteral("暂无会话"));
    messages_->set_self_user(user);
    contacts_->reset(folder_settings_key, user);
    groups_->close();
    update_request_banner();
    header_bar_->search().setFocus();
}

bool chat_widget::handle_file_drop(QEvent* event)
{
    if (event->type() == QEvent::DragLeave)
    {
        file_drop_hint_->hide();
        return false;
    }
    if (event->type() != QEvent::DragEnter && event->type() != QEvent::DragMove && event->type() != QEvent::Drop)
    {
        return false;
    }
    auto* drop = static_cast<QDropEvent*>(event);
    if (!drop->mimeData()->hasUrls())
    {
        return false;
    }
    QStringList paths;
    for (auto const& url : drop->mimeData()->urls())
    {
        auto path = local_file_path(url);
        if (!path.isEmpty())
        {
            paths.push_back(std::move(path));
        }
    }
    if (!can_send() || paths.isEmpty() || !(drop->possibleActions() & Qt::CopyAction))
    {
        file_drop_hint_->hide();
        drop->ignore();
        return true;
    }
    drop->setDropAction(Qt::CopyAction);
    drop->accept();
    if (event->type() == QEvent::Drop)
    {
        file_drop_hint_->hide();
        send_files(active_conversation_, paths);
    }
    else
    {
        file_drop_hint_->show();
    }
    return true;
}

void chat_widget::send_images(qint64 conversation, QList<QImage> const& images, QString const& caption)
{
    QList<std::pair<qint64, QString>> saved;
    for (auto const& image : images)
    {
        auto const id = chat::client::new_client_id();
        auto path = save_clipboard_image(image, id);
        if (!path)
        {
            set_message_status(path.error());
            continue;
        }
        saved.push_back({id, std::move(*path)});
    }
    for (qsizetype i = 0; i < saved.size(); ++i)
    {
        send_files(conversation, {saved[i].second}, saved[i].first, i + 1 == saved.size() ? caption : QString{});
    }
}

bool chat_widget::eventFilter(QObject* object, QEvent* event)
{
    if (messages_view_ && object == messages_view_->viewport() && messages_view_->selectionMode() == QAbstractItemView::NoSelection &&
        (event->type() == QEvent::MouseMove || event->type() == QEvent::MouseButtonPress || event->type() == QEvent::MouseButtonDblClick ||
         event->type() == QEvent::MouseButtonRelease) &&
        static_cast<message_delegate*>(messages_view_->itemDelegate())->select_text(*messages_view_, *static_cast<QMouseEvent*>(event)))
    {
        return true;
    }
    if (messages_view_ && object == messages_view_->viewport() &&
        (event->type() == QEvent::MouseButtonPress || event->type() == QEvent::MouseButtonRelease || event->type() == QEvent::MouseButtonDblClick ||
         event->type() == QEvent::ContextMenu))
    {
        auto point = event->type() == QEvent::ContextMenu ? static_cast<QContextMenuEvent*>(event)->pos()
                                                          : static_cast<QMouseEvent*>(event)->position().toPoint();
        auto index = messages_view_->indexAt(point);
        if (index.isValid())
        {
            if (!(event->type() == QEvent::MouseButtonRelease && messages_view_->selectionMode() == QAbstractItemView::ExtendedSelection) &&
                message_delegate::on_separator(messages_view_->item_option(index), index, point))
            {
                return true;
            }
        }
    }
    if (messages_view_ && object == messages_view_->viewport() && event->type() == QEvent::MouseButtonDblClick &&
        messages_view_->selectionMode() == QAbstractItemView::NoSelection && static_cast<QMouseEvent*>(event)->button() == Qt::LeftButton)
    {
        reply_on_double_click(messages_view_->indexAt(static_cast<QMouseEvent*>(event)->position().toPoint()));
        return true;
    }
    auto const type = event->type();
    auto const dragging = type == QEvent::DragEnter || type == QEvent::DragMove || type == QEvent::DragLeave || type == QEvent::Drop;
    if (dragging && (object->parent() == messages_view_ || composer_->drop_targets().contains(qobject_cast<QWidget*>(object))) &&
        handle_file_drop(event))
    {
        return true;
    }
    if (object == messages_view_ && event->type() == QEvent::KeyPress && messages_view_->selectionMode() == QAbstractItemView::NoSelection)
    {
        auto const* key = static_cast<QKeyEvent*>(event);
        if (key->matches(QKeySequence::Copy))
        {
            auto* delegate = static_cast<message_delegate*>(messages_view_->itemDelegate());
            const auto text = delegate->selected_text(delegate->text_index(), *messages_view_);
            if (!text.isEmpty())
            {
                QApplication::clipboard()->setText(text);
                return true;
            }
        }
        if (key->modifiers() == Qt::NoModifier && (key->key() == Qt::Key_Return || key->key() == Qt::Key_Enter))
        {
            auto index = messages_view_->currentIndex();
            auto kind = index.data(message_model::kContentRole).toString();
            auto poll = index.data(message_model::kPollRole).value<chat::poll_summary>();
            if (kind == QStringLiteral("bundle") || (kind == QStringLiteral("poll") && has_poll_results(poll)))
            {
                emit content_requested(active_conversation_, index.data(message_model::kIdRole).toLongLong(), kind);
                return true;
            }
        }
        if (connection_available_ && active_conversation_ > 0 && key->key() == Qt::Key_End &&
            (key->modifiers() == Qt::NoModifier || key->modifiers() == Qt::ControlModifier))
        {
            reading_->return_to_latest();
            return true;
        }
        if (key->modifiers() == Qt::NoModifier && (key->key() == Qt::Key_PageUp || key->key() == Qt::Key_PageDown))
        {
            if (key->key() == Qt::Key_PageUp && messages_view_->verticalScrollBar()->value() == messages_view_->verticalScrollBar()->minimum())
            {
                reading_->request_older();
            }
            if (key->key() == Qt::Key_PageDown && messages_view_->verticalScrollBar()->value() == messages_view_->verticalScrollBar()->maximum())
            {
                reading_->request_newer();
            }
            messages_view_->verticalScrollBar()->triggerAction(key->key() == Qt::Key_PageUp ? QAbstractSlider::SliderPageStepSub
                                                                                            : QAbstractSlider::SliderPageStepAdd);
            return true;
        }
    }
    if (object == messages_view_ && event->type() == QEvent::KeyPress && static_cast<QKeyEvent*>(event)->matches(QKeySequence::Copy))
    {
        auto const current = messages_view_->currentIndex();
        auto const text = current.data(message_model::kTextRole).toString();
        if (current.isValid() && !current.data(message_model::kDeletedRole).toBool() && !text.isEmpty())
        {
            QGuiApplication::clipboard()->setText(text);
        }
        return true;
    }
    if (object == messages_view_->viewport() && (event->type() == QEvent::Resize || event->type() == QEvent::Show))
    {
        QTimer::singleShot(0, messages_view_, [this] { load_visible_images(); });
    }
    return QWidget::eventFilter(object, event);
}

void chat_widget::load_visible_images()
{
    if (!connection_available_ || active_conversation_ <= 0 || messages_->rowCount() == 0)
    {
        return;
    }
    auto const first = messages_view_->indexAt(QPoint(0, 0));
    auto const last = messages_view_->indexAt(QPoint(0, messages_view_->viewport()->height() - 1));
    for (int row = first.isValid() ? first.row() : 0; row <= (last.isValid() ? last.row() : messages_->rowCount() - 1); ++row)
    {
        auto const index = messages_->index(row, 0);
        if (!messages_view_->visualRect(index).intersects(messages_view_->viewport()->rect()))
        {
            continue;
        }
        const auto id = index.data(message_model::kIdRole).toLongLong();
        if (id && index.data(message_model::kAttachmentTypeRole).toString().startsWith(QStringLiteral("image/")))
        {
            images_.observe(active_conversation_, id);
        }
    }
}

void chat_widget::set_loading()
{
    contacts_->set_loading();
    conversation_list_->set_status(QStringLiteral("正在加载…"));
}

void chat_widget::show_error(QString message) { toast_->show_message(std::move(message), toast_kind::kError); }

void chat_widget::show_info(QString message) { toast_->show_message(std::move(message), toast_kind::kInfo); }

void chat_widget::set_conversations_error(QString message) { conversation_list_->set_status(std::move(message)); }

void chat_widget::set_connection_available(bool available)
{
    if (!available)
    {
        messages_->clear_poll_requests();
    }
    if (connection_available_ == available)
    {
        return;
    }
    if (!available)
    {
        reading_->connection_lost();
        composer_->stop_typing();
        set_presences({});
        typing_users_.clear();
        update_chat_status();
        outgoing_->pause();
        show_outgoing();
        if (outgoing_->sending())
        {
            set_message_status(QStringLiteral("连接已断开，未发送的消息会在重新连接后自动发送"));
        }
    }
    if (!available && avatar_updating_)
    {
        finish_avatar_update(QStringLiteral("连接已断开，请重新上传头像。"));
    }
    connection_available_ = available;
    conversation_list_->set_connection_available(available);
    composer_->set_connection_available(available);
    emit connection_availability_changed();
    selection_->set_connection_available(available);
    images_.retry();
    if (available)
    {
        QTimer::singleShot(0, messages_view_, [this] { load_visible_images(); });
    }
    if (!available && active_group())
    {
        invalidate_members(active_conversation_);
    }
    header_bar_->set_online(available);
    drawer_->set_online(available);
    if (available && self_user_ > 0)
    {
        emit profile_requested(self_user_);
    }
    global_search_action_->setEnabled(available);
    reading_->set_connection_available(available);
    composer_->update_state();
    message_search_action_->setEnabled(available && active_conversation_ > 0);
    update_pinned_message();
    contacts_->set_connection_available(available);
    groups_->set_connection_available(available);
}

void chat_widget::set_connection_status(QString text, bool retry_enabled)
{
    connection_status_->setText(std::move(text));
    connection_status_->setEnabled(retry_enabled);
    connection_status_->setCursor(retry_enabled ? Qt::PointingHandCursor : Qt::ArrowCursor);
    connection_status_->setVisible(active_conversation_ > 0 && !connection_status_->text().isEmpty());
}

void chat_widget::apply_conversations(conversation_changes changes)
{
    if (changes.user != self_user_)
    {
        return;
    }
    if (changes.folders)
    {
        conversations_->set_folders(std::move(*changes.folders));
    }
    for (auto const& person : changes.people)
    {
        avatars_.observe(person.id, person.avatar);
        update_author(person.id, user_display_name(person.username, person.nickname, contacts_->remark(person.id)));
    }
    auto const previous_user = active_conversation_;
    auto const updated = [&changes](qint64 id) { return std::ranges::contains(changes.conversations, id, &conversation_data::id); };
    if (changes.complete)
    {
        for (auto const& item : conversations_->items())
        {
            if (!updated(item.id))
            {
                changes.removed.push_back(item.id);
            }
        }
    }
    if (updated(unlisted_))
    {
        unlisted_ = 0;
    }
    if (previous_user > 0 && changes.removed.contains(previous_user))
    {
        if (active_channel())
        {
            close_conversation(previous_user);
        }
        else
        {
            changes.removed.removeAll(previous_user);
            unlisted_ = previous_user;
        }
    }
    if (!changes.folders)
    {
        for (auto& item : changes.conversations)
        {
            if (auto shown = conversation(item.id))
            {
                shown->hidden = item.hidden;
                shown->activity = item.activity;
                shown->unread = item.unread;
                shown->unread_mention = item.unread_mention;
                shown->marked_unread = item.marked_unread;
                shown->last_message_id = item.last_message_id;
                shown->last_timestamp = item.last_timestamp;
                shown->last_text = std::move(item.last_text);
                item = std::move(*shown);
            }
        }
    }
    for (auto& item : changes.conversations)
    {
        item.online = item.direct() && presence_.value(item.user).online;
        if (item.id == previous_user && reading_->viewing_latest())
        {
            item.unread = 0;
            item.unread_mention = false;
        }
    }
    conversations_->merge(std::move(changes.conversations), changes.removed);
    if (connection_available_ && outgoing_->apply_rooms(conversations_->items()))
    {
        show_outgoing();
    }
    reading_->update();
    composer_->update_state();
    update_pinned_message();
    if (changes.replaced)
    {
        reading_->reload();
    }
    if (conversations_->rowCount() == 0)
    {
        conversation_list_->set_status(QStringLiteral("暂无会话"));
        conversation_list_->clear_selection();
        return;
    }

    conversation_list_->refresh_filter();
    if (previous_user > 0)
    {
        auto const index = conversations_->index_for_conversation(previous_user);
        if (!index.isValid())
        {
            conversation_list_->clear_selection();
            return;
        }

        conversation_list_->select(previous_user);
        if (auto const* item = conversations_->conversation_at(index))
        {
            active_username_ = item->username;
            update_chat_header(item->username);
        }
        return;
    }

    conversation_list_->clear_selection();
}

void chat_widget::update_author(qint64 user, QString const& name)
{
    messages_->update_author(user, name);
    composer_->update_author(user, name);
}

void chat_widget::set_typing(qint64 conversation, qint64 user, QString username, bool typing)
{
    if (!connection_available_ || conversation != active_conversation_ || user == self_user_)
    {
        return;
    }
    if (typing)
    {
        typing_users_.insert(user, {std::move(username), QDeadlineTimer(5000)});
    }
    else
    {
        typing_users_.remove(user);
    }
    update_chat_status();
}

void chat_widget::update_chat_status()
{
    if (!active_conversation_)
    {
        return;
    }
    QStringList names;
    for (auto const& user : typing_users_)
    {
        names.push_back(user.username);
    }
    QString text;
    if (!names.isEmpty())
    {
        std::ranges::stable_sort(names, natural_less);
        text = !active_group()
                   ? QStringLiteral("正在输入…")
                   : names.mid(0, 3).join(QStringLiteral("、")) + (names.size() > 3 ? QStringLiteral("等人正在输入…") : QStringLiteral("正在输入…"));
    }
    else if (active_channel())
    {
        if (const auto room = conversation(active_conversation_))
        {
            text = QStringLiteral("频道 #%1 · %2 位订阅者").arg(room->id).arg(room->member_count > 0 ? room->member_count - 1 : 0);
        }
    }
    else if (active_group())
    {
        if (const auto room = conversation(active_conversation_))
        {
            text = QStringLiteral("%1 位成员").arg(room->member_count);
        }
    }
    else if (const auto peer = presence_.constFind(active_peer_); peer != presence_.cend())
    {
        text = presence_text(peer->online);
    }
    header_->set_status(text);
}

void chat_widget::set_presences(QList<presence_data> users)
{
    for (auto const& old : presence_)
    {
        conversations_->set_online(old.user, false);
        contacts_->set_presence(old.user, false);
    }
    presence_.clear();
    for (auto& user : users)
    {
        set_presence(std::move(user));
    }
    update_chat_status();
}

void chat_widget::set_presence(presence_data user)
{
    if (user.user <= 0 || !contacts_->is_contact(user.user))
    {
        return;
    }

    presence_.insert(user.user, user);
    const auto stopped_typing = !user.online && typing_users_.remove(user.user);
    if (stopped_typing || user.user == active_peer_)
    {
        update_chat_status();
    }
    conversations_->set_online(user.user, user.online);
    contacts_->set_presence(user.user, user.online);
}

void chat_widget::set_messages(qint64 user,
                               QList<message_data> messages,
                               read_positions positions,
                               history_page page,
                               bool has_more,
                               bool has_newer,
                               std::optional<qint64> first_unread,
                               bool reset,
                               bool local)
{
    if (user != active_conversation_)
    {
        chat::diagnostics::log(
            "layer=qt event=history_ignored conversation={} active={} page={}", user, active_conversation_, static_cast<int>(page));
        return;
    }

    const bool position_page = page == history_page::kLatest || page == history_page::kUnread || page == history_page::kAround;
    const auto page_end = messages.isEmpty() ? 0 : messages.back().id;
    reading_->apply_page({page, has_more, has_newer, first_unread, page_end, position_page && local && connection_available_},
                         [&](qint64 previous_first, qint64 previous_tail)
                         {
                             for (auto const& message : messages)
                             {
                                 settle(message);
                             }
                             for (auto it = messages.begin(); it != messages.end();)
                             {
                                 it = visible_message(*it) ? std::next(it) : messages.erase(it);
                             }
                             const auto first = messages.isEmpty() ? 0 : messages.front().id;
                             const auto last = messages.isEmpty() ? 0 : messages.back().id;
                             const bool disjoint = first && previous_first && (first > previous_tail || last < previous_first);
                             const bool replaces = position_page && (reset || disjoint);
                             if (replaces)
                             {
                                 messages_->discard_stored_rows();
                             }
                             messages_->merge_messages(std::move(messages));
                             messages_->set_read_positions(std::move(positions));
                             return reading_navigator::page_extent{first, last, replaces};
                         });
}

void chat_widget::locate_message(qint64 conversation, qint64 message)
{
    if (message <= 0)
    {
        return;
    }
    auto const room = this->conversation(conversation);
    if (!room)
    {
        show_error(QStringLiteral("这条消息所在的会话已不可用"));
        return;
    }
    if (message <= history_floor(conversation))
    {
        show_error(QStringLiteral("这条消息已被清空"));
        return;
    }
    for (auto* modal = qobject_cast<QDialog*>(QApplication::activeModalWidget()); modal;)
    {
        modal->reject();
        auto* next = qobject_cast<QDialog*>(QApplication::activeModalWidget());
        modal = next == modal ? nullptr : next;
    }
    if (conversation == active_conversation_)
    {
        reading_->jump_to(message);
        return;
    }
    reading_->enter_at(conversation, message);
    open_conversation(*room);
}

void chat_widget::set_read_message(qint64 conversation, qint64 user, qint64 message)
{
    if (conversation == active_conversation_)
    {
        messages_->set_read_message(user, message);
        reading_->update();
    }
}

void chat_widget::invalidate_members(qint64 conversation)
{
    if (conversation == active_conversation_ && active_group())
    {
        messages_->set_members({});
    }
}

void chat_widget::finish_poll_write(qint64 room, qint64 message, QString error)
{
    messages_->set_poll_pending(message, false);
    if (!messages_->message_index(message).data(message_model::kPollRole).value<chat::poll_summary>().multiple)
    {
        messages_->set_poll_draft(message, 0);
    }
    if (active_conversation_ == room && !error.isEmpty())
    {
        show_error(error);
    }
}

void chat_widget::update_poll(chat::poll_update const& update)
{
    if (update.conversation != active_conversation_ || update.message <= history_floor(update.conversation))
    {
        return;
    }
    messages_->set_poll(update.message, update.summary);
}

void chat_widget::add_message(qint64 user, message_data message)
{
    chat::diagnostics::log("layer=qt event=message_received user={} conversation={} sender={} client_id={} message_id={}",
                           self_user_,
                           message.conversation,
                           message.from,
                           message.client_id,
                           message.id);
    if (!visible_message(message) || user != active_conversation_)
    {
        settle(message);
        return;
    }

    reading_->observe_tail(message.id);
    if (!reading_->tail_loaded() || !reading_->loaded())
    {
        settle(message);
        return;
    }

    auto const read = reading_->effective_read_position();
    bool const new_run = !messages_->unread_boundary() || !messages_->next_incoming(read).isValid();
    const bool at_end = reading_->viewing_latest();
    const bool clear_boundary = new_run && at_end && message.id > read;
    auto const boundary = new_run && !at_end && message.from != self_user_ && !message.deleted && message.id > read ? message.id : 0;
    auto const id = message.id;
    auto const poll = message.poll ? id : 0;
    reading_->preserve(
        [&]
        {
            settle(message);
            if (!messages_->add_message(std::move(message)))
            {
                return;
            }
            chat::diagnostics::log("layer=qt event=message_applied user={} conversation={} message_id={}", self_user_, user, id);
            if (clear_boundary)
            {
                messages_->set_unread_boundary(0);
            }
            if (boundary)
            {
                messages_->set_unread_boundary(boundary);
            }
            if (poll)
            {
                emit live_poll_added(user, poll);
            }
            set_message_status({});
        });
    reading_->mark_visible();
}

void chat_widget::update_message(message_data message)
{
    if (message.deleted)
    {
        composer_->discard_draft_reply(message.conversation, message.id, true);
    }
    if (!visible_message(message))
    {
        return;
    }
    if (message.deleted && message.conversation == active_conversation_ && reading_->tail_loaded() && message.id >= messages_->first_message_id())
    {
        messages_->add_message(message);
    }
    messages_->update_message(message);
    if (chat::diagnostics::enabled())
    {
        chat::diagnostics::log("layer=qt event=message_update user={} conversation={} message_id={} loaded={} edited_at={} deleted={}",
                               self_user_,
                               message.conversation,
                               message.id,
                               message.conversation == active_conversation_ && messages_->message_index(message.id).isValid(),
                               message.edited_at,
                               message.deleted);
    }
    if (message.conversation != active_conversation_)
    {
        return;
    }
    if (message.deleted)
    {
        reading_->message_deleted(message.id);
    }
    composer_->update_message(message);
}

bool chat_widget::set_reactions(qint64 conversation, qint64 message, qint64 revision, QList<reaction_data> reactions)
{
    return conversation != active_conversation_ || message <= history_floor(conversation) ||
           messages_->set_reactions(message, revision, std::move(reactions)) || !reading_->tail_loaded();
}

void chat_widget::finish_send(qint64 conversation, qint64 client_id, message_data message, QString error, send_status status)
{
    if (status == send_status::kUnavailable)
    {
        outgoing_->interrupt_conversation(conversation, connection_available_);
        if (conversation == active_conversation_)
        {
            show_outgoing();
        }
        return;
    }
    if (status == send_status::kSent)
    {
        update_message(message);
        add_message(conversation, std::move(message));
        return;
    }
    outgoing_->fail(conversation, client_id, error);
}

void chat_widget::restore_attachment(
    qint64 conversation, qint64 id, QString path, QString caption, qint64 size, qint64 reply, qint64 confirmed, std::optional<voice_data> voice)
{
    outgoing_->restore_attachment(conversation, id, std::move(path), std::move(caption), size, reply, confirmed, std::move(voice));
}
void chat_widget::attachment_progress(qint64 id, qint64 bytes, qint64) { outgoing_->progress(id, bytes); }
void chat_widget::attachment_cancelled(qint64 id) { outgoing_->cancel(id); }
void chat_widget::set_message_error(qint64 user, QString message)
{
    if (user == active_conversation_)
    {
        set_message_status(std::move(message));
    }
}

void chat_widget::set_history_error(qint64 conversation, QString message)
{
    if (conversation == active_conversation_)
    {
        reading_->history_failed();
        set_message_status(std::move(message));
    }
}

void chat_widget::read_failed(qint64 conversation)
{
    if (conversation == active_conversation_)
    {
        reading_->read_failed();
    }
}

qint64 chat_widget::active_conversation() const noexcept { return active_conversation_; }

qint64 chat_widget::latest_message_id() const { return messages_->last_message_id(); }

void chat_widget::update_drawer_account()
{
    drawer_->set_account(self_user_, user_display_name(self_username_, self_nickname_, {}), self_username_, avatars_.image(self_user_));
}

void chat_widget::refresh_theme()
{
    header_bar_->refresh_theme();
    header_->refresh_theme();
    chat_headers_->setFixedHeight(chat_theme::metrics().sidebar.header_height());
    drawer_->refresh_theme();
    request_banner_->refresh_theme();
    groups_->refresh_theme();
    reading_->refresh_theme();
    composer_->refresh_theme();
    if (active_conversation_ > 0)
    {
        update_chat_header(active_username_);
    }
    contacts_->refresh_theme();
    for (auto* view : findChildren<QAbstractItemView*>())
    {
        view->doItemsLayout();
        view->viewport()->update();
    }
}

void chat_widget::update_request_banner()
{
    qint64 join_requests = 0;
    for (auto const& item : conversations_->items())
    {
        join_requests += item.join_requests;
    }
    conversation_list_->watch_mute_expiry();
    request_banner_->set_join_requests(join_requests);
}

void chat_widget::open_chat(qint64 user, QString username)
{
    if (connection_available_ && contacts_->is_contact(user))
    {
        emit direct_conversation_requested(user, std::move(username));
    }
}

void chat_widget::open_conversation(conversation_data conversation)
{
    auto const user = conversation.id;
    if (user <= 0)
    {
        return;
    }
    if (user != active_conversation_)
    {
        composer_->close_popups();
        close_poll_results();
    }
    auto const existing = conversations_->index_for_conversation(user);
    auto const* listed = conversations_->conversation_at(existing);
    if (connection_available_ && (conversation.marked_unread || (listed && listed->marked_unread)))
    {
        emit unread_mark_requested(user, false);
    }
    if (!existing.isValid())
    {
        conversations_->merge({conversation}, {});
    }
    auto username = conversation.username;
    active_peer_ = conversation.user;
    active_kind_ = conversation.kind;

    active_username_ = std::move(username);

    conversation_list_->select(user);

    if (active_conversation_ == user)
    {
        update_chat_header(active_username_);
        composer_->update_state();
        if (!reading_->loaded() && !reading_->loading())
        {
            reading_->set_loading(true);
            set_message_status({});
            reading_->request_entry_history();
            if (connection_available_)
            {
                emit conversation_selected(active_conversation_, active_group());
            }
        }
        composer_->focus_editor();
        return;
    }

    close_poll_results();
    composer_->flush_draft();
    composer_->stop_typing();
    typing_users_.clear();
    update_chat_status();
    images_.discard_queued();
    voices_.stop();
    drop_unlisted();
    if (!existing.isValid())
    {
        unlisted_ = user;
    }
    active_conversation_ = user;
    composer_->open(user, !conversation.direct());
    reading_->enter(user);
    ++conversation_visit_;
    update_chat_header(active_username_);
    message_search_action_->setEnabled(connection_available_);
    selection_->set_selecting(false);
    messages_->reset(active_conversation_, active_kind_);
    composer_->load_draft_reply();
    show_outgoing();
    update_pinned_message();
    reading_->set_loading(true);
    set_message_status({});
    composer_->update_state();
    composer_->focus_editor();
    reading_->request_entry_history();
    if (connection_available_)
    {
        emit conversation_selected(active_conversation_, active_group());
    }
}

void chat_widget::hide_conversation(qint64 conversation) { leave_conversation(conversation); }
bool chat_widget::visible_message(message_data& message) const
{
    auto floor = history_floor(message.conversation);
    if (message.reply.id <= floor)
    {
        message.reply = {};
    }
    return !message.acknowledgement_only && message.id > floor;
}
void chat_widget::discard_history(qint64 conversation, qint64 floor)
{
    if (floor <= history_floor(conversation))
    {
        return;
    }
    history_floors_.insert(conversation, floor);
    reading_->forget_through(conversation, floor);
    emit history_discarded(conversation, floor);
    conversations_->discard_through(conversation, floor);
    images_.remove(conversation, 1, floor);
    outgoing_->discard_replies(conversation, floor);
    composer_->discard_draft_reply(conversation, floor);
    if (conversation != active_conversation_)
    {
        return;
    }
    reading_->discard_through(floor);
    update_pinned_message();
    show_outgoing();
}
void chat_widget::invalidate_draft_replies(QList<qint64> const& conversations)
{
    for (auto const id : conversations)
    {
        composer_->discard_draft_reply(id, std::numeric_limits<qint64>::max());
    }
}

void chat_widget::close_conversation(qint64 conversation)
{
    composer_->discard_draft_reply(conversation, std::numeric_limits<qint64>::max());
    outgoing_->interrupt_conversation(conversation, connection_available_);
    leave_conversation(conversation);
}

void chat_widget::leave_conversation(qint64 conversation)
{
    reading_->forget(conversation);
    conversations_->remove_conversation(conversation);
    if (conversations_->rowCount() == 0)
    {
        conversation_list_->set_status(QStringLiteral("暂无会话"));
    }
    conversation_list_->refresh_filter();
    update_request_banner();
    if (conversation != active_conversation_)
    {
        images_.remove(conversation);
        return;
    }
    deactivate_conversation();
    images_.remove(conversation);
}

void chat_widget::drop_unlisted()
{
    if (auto const conversation = std::exchange(unlisted_, 0))
    {
        conversations_->remove_conversation(conversation);
    }
}

void chat_widget::deactivate_conversation()
{
    drop_unlisted();
    close_poll_results();
    composer_->flush_draft();
    composer_->stop_typing();
    typing_users_.clear();
    update_chat_status();
    active_conversation_ = 0;
    composer_->leave();
    reading_->leave();
    ++conversation_visit_;
    update_pinned_message();
    active_peer_ = 0;
    active_kind_ = chat::conversation_kind::kDirect;
    active_username_.clear();
    selection_->set_selecting(false);
    messages_->reset(0);
    conversation_list_->clear_selection();
    update_chat_header({});
    message_search_action_->setEnabled(false);
    set_message_status({});
}

void chat_widget::update_pinned_message()
{
    auto const item = conversation(active_conversation_);
    if (active_group() && item && item->pinned_message.id > 0)
    {
        pinned_bar_->show_pinned(
            QStringLiteral("置顶消息 · %1：%2").arg(item->pinned_message.username, grapheme_prefix(item->pinned_message.text.simplified(), 80)),
            messages_->can_manage_group(),
            connection_available_);
    }
    else
    {
        pinned_bar_->hide_pinned(connection_available_);
    }
}

void chat_widget::set_members(qint64 conversation, QList<member_data> members, QString const& error)
{
    if (conversation != active_conversation_ || !error.isEmpty())
    {
        return;
    }
    for (auto const& member : members)
    {
        avatars_.observe(member.id, member.avatar);
    }
    messages_->set_members(members);
    update_pinned_message();
    for (auto it = typing_users_.begin(); it != typing_users_.end();)
    {
        auto const present = std::any_of(members.begin(), members.end(), [id = it.key()](auto const& member) { return member.id == id; });
        it = present ? std::next(it) : typing_users_.erase(it);
    }
    update_chat_status();
}

void chat_widget::show_read_details(qint64 conversation, qint64 message)
{
    read_details_dialog dialog(*messages_, avatars_, message, [this, conversation] { return active_conversation_ == conversation; }, this);
    if (dialog.refresh())
    {
        dialog.exec();
    }
}

std::optional<conversation_data> chat_widget::conversation(qint64 id) const
{
    if (auto const* item = conversations_->conversation_at(conversations_->index_for_conversation(id)))
    {
        return *item;
    }
    return std::nullopt;
}

void chat_widget::set_notifications(qint64 conversation, chat::notification_level level, qint64 until)
{
    conversations_->set_notifications(conversation, level, until);
}
void chat_widget::set_conversation_pinned(qint64 conversation, bool pinned) { conversations_->set_pinned(conversation, pinned); }

void chat_widget::join_group()
{
    if (join_dialog_)
    {
        join_dialog_->raise();
        join_dialog_->activateWindow();
        return;
    }
    join_group_dialog dialog(this);
    join_dialog_ = &dialog;
    connect(&dialog,
            &join_group_dialog::join_requested,
            this,
            [this, &dialog](QString const& token)
            {
                if (!connection_available_)
                {
                    dialog.finish(QStringLiteral("连接已断开，请重连后再试"));
                    return;
                }
                emit group_join_requested(token);
            });
    dialog.exec();
}

void chat_widget::finish_group_join(QString error)
{
    if (join_dialog_)
    {
        join_dialog_->finish(error);
    }
}

void chat_widget::create_group()
{
    if (!connection_available_)
    {
        return;
    }
    create_group_dialog dialog(this);
    auto refresh = [this, &dialog] { dialog.set_contacts(contacts_->model(), self_user_, avatars_); };
    connect(&contacts_->model(), &QAbstractItemModel::modelReset, &dialog, refresh);
    refresh();
    if (dialog.exec() != QDialog::Accepted || !connection_available_)
    {
        return;
    }
    auto members = dialog.selected_members();
    members.removeIf([this](qint64 user) { return !contacts_->is_contact(user); });
    if (!members.empty())
    {
        emit group_create_requested(dialog.group_title(), std::move(members));
    }
}

void chat_widget::update_pending_text(qint64 conversation,
                                      qint64 client_id,
                                      QString text,
                                      qint64 reply,
                                      qint64 created,
                                      bool sending,
                                      QString rejection,
                                      bool unavailable,
                                      chat::text_options options)
{
    auto quote = conversation == active_conversation_ ? composer_->quote(reply) : quoted_message_data{};
    outgoing_->set_text(
        conversation, client_id, std::move(text), std::move(quote), reply, created, sending, std::move(rejection), unavailable, options);
}

void chat_widget::discard_pending_text(qint64 client_id) { outgoing_->discard_text(client_id); }

void chat_widget::reconcile_pending_texts(QList<qint64> client_ids) { outgoing_->keep_texts(client_ids); }

void chat_widget::activate_upload(qint64 id, file_action action)
{
    auto const* item = outgoing_->find(id);
    if (!connection_available_ || !item || item->path.isEmpty())
    {
        return;
    }
    if (action == file_action::kCancel || (action == file_action::kPause && !item->failed))
    {
        emit attachment_interrupt_requested(id, action == file_action::kCancel, item->path);
    }
    else if (action == file_action::kResume && item->failed)
    {
        auto const room = conversation(item->conversation);
        if (!room || room->speech_blocked() || item->unavailable)
        {
            return;
        }
        outgoing_->resume(id);
        show_outgoing();
        submit(*item);
    }
}

void chat_widget::add_upload_actions(QMenu& menu, qint64 id, std::optional<quint64> visit)
{
    auto const* item = outgoing_->find(id);
    if (!item || item->path.isEmpty())
    {
        return;
    }
    auto room = conversation(item->conversation);
    auto paused = item->failed;
    auto* toggle = menu.addAction(paused ? QStringLiteral("继续上传") : QStringLiteral("暂停上传"));
    toggle->setEnabled(connection_available_ && (!paused || (!item->unavailable && room && !room->speech_blocked())));
    auto activate = [this, id, visit](file_action action)
    {
        if (!visit || *visit == conversation_visit_)
        {
            activate_upload(id, action);
        }
    };
    connect(toggle, &QAction::triggered, this, [activate, paused] { activate(paused ? file_action::kResume : file_action::kPause); });
    auto* cancel = menu.addAction(QStringLiteral("取消上传"));
    cancel->setEnabled(connection_available_);
    connect(cancel, &QAction::triggered, this, [activate] { activate(file_action::kCancel); });
}

void chat_widget::choose_attachment(qint64 target)
{
    auto const visit = conversation_visit_;
    QFileDialog dialog(this, QStringLiteral("发送文件或图片"));
    dialog.setFileMode(QFileDialog::ExistingFiles);
    connect(messages_,
            &QAbstractItemModel::modelReset,
            &dialog,
            [this, &dialog, visit]
            {
                if (visit != conversation_visit_)
                {
                    dialog.reject();
                }
            });
    if (dialog.exec() == QDialog::Accepted && visit == conversation_visit_)
    {
        auto const paths = dialog.selectedFiles();
        if (!paths.isEmpty())
        {
            send_files(target, paths);
        }
    }
}

void chat_widget::send_files(qint64 target, QStringList const& paths, qint64 clipboard_id, QString const& caption)
{
    auto const room = conversation(target);
    if (!connection_available_ || !room || room->speech_blocked())
    {
        set_message_status(room && room->speech_blocked() ? room->speech_block_reason() + QStringLiteral("，暂时无法发送文件")
                                                          : QStringLiteral("当前会话暂时无法发送文件"));
        return;
    }
    bool const use_reply = target == active_conversation_;
    auto const reply = use_reply ? composer_->quote(composer_->reply_target()) : quoted_message_data{};
    QStringList errors;
    for (auto const& path : paths)
    {
        QFileInfo const file(path);
        QString error;
        if (!file.isFile() || !file.isReadable())
        {
            error = QStringLiteral("文件不存在、不是普通文件或无法读取");
        }
        else if (file.size() > chat::kMaxAttachmentSize)
        {
            error = QStringLiteral("文件不能超过 %1 GiB").arg(chat::kMaxAttachmentSize / (1024LL * 1024 * 1024));
        }
        if (!error.isEmpty())
        {
            errors.push_back(QStringLiteral("%1：%2").arg(file.fileName(), error));
            if (clipboard_id != 0)
            {
                remove_owned_upload(path, clipboard_id);
            }
            continue;
        }
        outgoing_item item;
        item.client_id = clipboard_id != 0 ? clipboard_id : chat::client::new_client_id();
        item.conversation = target;
        item.filename = file.fileName();
        item.path = file.absoluteFilePath();
        item.caption = caption;
        item.size = file.size();
        item.error = QStringLiteral("正在校验文件…");
        item.reply = reply;
        queue_outgoing(std::move(item));
    }
    if (use_reply && errors.size() != paths.size() && composer_->reply_target() != 0)
    {
        composer_->clear_reply();
    }
    if (!errors.isEmpty())
    {
        set_message_status(errors.join(u'\n'));
    }
}

void chat_widget::send_voice(qint64 target, qint64 client_id, QString const& path, voice_data const& voice)
{
    auto const room = conversation(target);
    QFileInfo const file(path);
    if (!connection_available_ || !room || room->speech_blocked() || !file.isFile() || file.size() > chat::kMaxVoiceSize)
    {
        remove_owned_upload(path, client_id);
        set_message_status(room && room->speech_blocked()      ? room->speech_block_reason() + QStringLiteral("，暂时无法发送语音")
                           : file.size() > chat::kMaxVoiceSize ? QStringLiteral("语音文件超过 8 MiB，无法发送")
                                                               : QStringLiteral("当前会话暂时无法发送语音"));
        return;
    }
    bool const use_reply = target == active_conversation_;
    outgoing_item item;
    item.client_id = client_id;
    item.conversation = target;
    item.filename = file.fileName();
    item.path = file.absoluteFilePath();
    item.size = file.size();
    item.voice = voice;
    item.error = QStringLiteral("正在校验文件…");
    item.reply = use_reply ? composer_->quote(composer_->reply_target()) : quoted_message_data{};
    queue_outgoing(std::move(item));
    if (use_reply && composer_->reply_target() != 0)
    {
        composer_->clear_reply();
    }
}

void chat_widget::queue_outgoing(outgoing_item item)
{
    auto const& queued = outgoing_->add(std::move(item));
    if (queued.conversation != active_conversation_)
    {
        submit(queued);
        return;
    }
    composer_->stop_typing();
    reading_->return_to_latest();
    show_outgoing();
    composer_->update_state();
    submit(queued);
}

void chat_widget::submit(outgoing_item const& item)
{
    emit attachment_send_requested(item.conversation, item.path, item.caption, item.reply.id, item.client_id, item.voice);
}

void chat_widget::show_outgoing()
{
    if (reading_->loaded() && !reading_->tail_loaded())
    {
        messages_->set_pending({});
        return;
    }
    QList<message_model::pending_message> pending;
    for (auto const& item : outgoing_->items())
    {
        if (item.conversation != active_conversation_)
        {
            continue;
        }
        message_data message;
        message.conversation = item.conversation;
        message.from = self_user_;
        message.username = self_username_;
        message.timestamp = item.created;
        message.text = item.text;
        message.markdown = item.options.markdown;
        message.mention_all = item.options.mention_all;
        message.reply = item.reply.id > 0 ? composer_->quote(item.reply.id) : quoted_message_data{};
        if (message.reply.username.isEmpty())
        {
            message.reply = item.reply.username.isEmpty() ? quoted_message_data{} : item.reply;
        }
        message.client_id = item.client_id;
        if (!item.filename.isEmpty())
        {
            message.attachment = attachment_data{item.filename,
                                                 item.voice                ? QString::fromLatin1(chat::kVoiceMediaType)
                                                 : item.thumbnail.isNull() ? QStringLiteral("application/octet-stream")
                                                                           : QStringLiteral("image/preview"),
                                                 item.size,
                                                 item.voice};
            message.caption = item.caption;
        }
        pending.push_back({
            .message = std::move(message),
            .failed = item.failed,
            .error = item.error,
            .waiting = item.waiting,
            .transfer = item.path.isEmpty() ? file_transfer{} : item.upload_transfer(),
            .thumbnail = item.thumbnail,
        });
    }
    reading_->preserve([&] { messages_->set_pending(std::move(pending)); });
}

void chat_widget::settle(message_data const& message) { outgoing_->settle(message, self_user_); }

std::optional<presence_data> chat_widget::member_presence(qint64 user) const
{
    auto const found = presence_.constFind(user);
    return found != presence_.cend() ? std::optional{*found} : std::nullopt;
}

void chat_widget::show_user_details(qint64 user, QString const& username, QWidget* profile_parent)
{
    if (user <= 0 || username.isEmpty())
    {
        return;
    }
    auto* contacts_parent = contacts_->dialog_parent();
    profile_dialog dialog(*this,
                          client_,
                          user,
                          username,
                          profile_parent    ? profile_parent
                          : contacts_parent ? contacts_parent
                                            : static_cast<QWidget*>(this));
    connect(&dialog, &profile_dialog::chat_requested, this, &chat_widget::open_chat);
    connect(&dialog, &profile_dialog::profile_requested, this, &chat_widget::profile_requested);
    connect(&dialog, &profile_dialog::profile_edit_requested, this, &chat_widget::profile_edit_requested);
    connect(&dialog, &profile_dialog::contact_remove_requested, this, &chat_widget::contact_remove_requested);
    connect(&dialog, &profile_dialog::profile_bookmarks_requested, this, &chat_widget::profile_bookmarks_requested);
    connect(&dialog, &profile_dialog::chat_history_requested, this, &chat_widget::chat_history_requested);
    connect(&dialog, &profile_dialog::notification_level_requested, this, &chat_widget::notification_level_requested);
    emit profile_requested(user);
    dialog.exec();
}

void chat_widget::set_avatar(QByteArray data)
{
    avatar_updating_ = true;
    emit avatar_set_requested(std::move(data));
}

void chat_widget::clear_avatar()
{
    avatar_updating_ = true;
    emit avatar_clear_requested();
}

void chat_widget::set_message_status(QString message)
{
    if (!message.isEmpty())
    {
        message_loading_->stop();
    }
    message_status_->setText(std::move(message));
    message_status_->setVisible(active_conversation_ > 0 && !message_status_->text().isEmpty());
}

void chat_widget::update_empty_hint()
{
    auto const active = active_conversation_ > 0;
    empty_conversation_hint_->setText(!active         ? QStringLiteral("选择一个对话开始聊天")
                                      : active_channel() ? QStringLiteral("频道暂时没有发布内容")
                                      : active_group() ? QStringLiteral("还没有消息，来说点什么吧")
                                                      : QStringLiteral("还没有消息，打个招呼吧"));
    empty_conversation_hint_->setVisible(!active || (reading_->loaded() && messages_->rowCount() == 0));
}

void chat_widget::update_chat_header(QString const& username)
{
    auto const active = active_conversation_ > 0;
    chat_headers_->setVisible(active);
    update_empty_hint();
    connection_status_->setVisible(active && !connection_status_->text().isEmpty());
    if (!active)
    {
        return;
    }
    auto const item = conversation(active_conversation_);
    const auto name = item ? item->display_name() : username;
    auto const image = avatars_.image(active_kind_ != chat::conversation_kind::kDirect ? -active_conversation_ : active_peer_);
    header_->show_conversation(
        name, avatar_icon(active_group() ? name : username, chat_theme::metrics().chat.title_icon, image, active_group() ? active_conversation_ : 0));
    update_chat_status();
}

void chat_widget::finish_avatar_update(QString error)
{
    avatar_updating_ = false;
    emit avatar_update_finished(std::move(error));
}

void chat_widget::choose_forward_target(QList<QPersistentModelIndex> const& rows)
{
    if (!connection_available_ || rows.isEmpty())
    {
        return;
    }
    auto const owner = self_user_;
    auto const visit = conversation_visit_;
    auto const unchanged = [this, owner, visit] { return connection_available_ && self_user_ == owner && visit == conversation_visit_; };
    forward_dialog dialog(
        {*conversations_, *contacts_, *messages_, avatars_, [this](qint64 user) { return member_presence(user); }, unchanged}, rows, this);
    connect(this, &chat_widget::conversation_selected, &dialog, &QDialog::reject);
    if (dialog.exec() != QDialog::Accepted || !unchanged())
    {
        return;
    }
    auto choice = dialog.choice();
    if (!choice)
    {
        return;
    }
    if (!choice->conversation)
    {
        if (contacts_->is_contact(choice->peer))
        {
            emit forward_to_contact_requested(choice->peer, std::move(choice->messages), choice->merged);
            selection_->set_selecting(false);
        }
        return;
    }
    auto const room = conversation(choice->conversation);
    if (!room || room->speech_blocked())
    {
        return;
    }
    if (choice->merged)
    {
        emit bundle_requested(choice->conversation, std::move(choice->messages));
    }
    else
    {
        emit forward_requested(choice->conversation, std::move(choice->messages));
    }
    selection_->set_selecting(false);
}
