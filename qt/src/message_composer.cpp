#include "message_composer.hpp"
#include "bot_commands.hpp"

#include <algorithm>
#include <cmath>
#include <limits>
#include <utility>

#include <QAbstractTextDocumentLayout>
#include <QAction>
#include <QApplication>
#include <QBoxLayout>
#include <QClipboard>
#include <QCursor>
#include <QDateTime>
#include <QFileInfo>
#include <QFocusEvent>
#include <QFontMetricsF>
#include <QFrame>
#include <QGridLayout>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QInputMethod>
#include <QKeyEvent>
#include <QLabel>
#include <QMenu>
#include <QMimeData>
#include <QMouseEvent>
#include <QPlainTextEdit>
#include <QScreen>
#include <QSignalBlocker>
#include <QTextBlock>
#include <QTextCursor>
#include <QTextDocument>
#include <QTextLayout>
#include <QTimer>
#include <QToolButton>
#include <QUrl>
#include <QVBoxLayout>
#include <QtMath>

#include <chat/text.hpp>

#include "clipboard_image.hpp"
#include "compose_images.hpp"
#include "contacts_panel.hpp"
#include "conversation_model.hpp"
#include "emoji_panel.hpp"
#include "emoji_segments.hpp"
#include "emoji_text.hpp"
#include "icons.hpp"
#include "message_model.hpp"
#include "natural_order.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "tool_tips.hpp"
#include "voice_presentation.hpp"
#include "voice_record_bar.hpp"
#include "voice_recorder.hpp"

class attachment_menu final : public QMenu
{
   public:
    attachment_menu(QToolButton& button, std::function<bool()> available) : QMenu(&button), button_(button), available_(std::move(available))
    {
        setObjectName(QStringLiteral("attachmentMenu"));
        setAccessibleName(QStringLiteral("附件"));
        setMouseTracking(true);
        button_.installEventFilter(this);
        open_delay_.setSingleShot(true);
        open_delay_.setInterval(200);
        close_delay_.setSingleShot(true);
        close_delay_.setInterval(150);
        connect(&open_delay_,
                &QTimer::timeout,
                this,
                [this]
                {
                    if (button_.isActiveWindow() && anchor().contains(QCursor::pos()))
                    {
                        show_at_button();
                    }
                });
        connect(&close_delay_,
                &QTimer::timeout,
                this,
                [this]
                {
                    if (!contains_pointer())
                    {
                        hide();
                    }
                });
        connect(this,
                &QMenu::aboutToHide,
                this,
                [this]
                {
                    close_delay_.stop();
                    hover_blocked_ = anchor().contains(QCursor::pos());
                });
    }

    void show_at_button()
    {
        open_delay_.stop();
        if (isVisible() || !available_() || !button_.isVisible())
        {
            return;
        }
        auto const area = button_.screen()->availableGeometry();
        auto const rect = anchor();
        auto const size = sizeHint();
        auto const x = std::clamp(rect.left(), area.left(), std::max(area.left(), area.right() + 1 - size.width()));
        auto const top = rect.top() - size.height();
        auto const bottom = rect.bottom() + 1;
        auto const y = top >= area.top() ? top : std::min(bottom, std::max(area.top(), area.bottom() + 1 - size.height()));
        popup(QPoint(x, y));
    }

    void cancel()
    {
        open_delay_.stop();
        close_delay_.stop();
        hide();
    }

   private:
    QRect anchor() const { return QRect(button_.mapToGlobal(QPoint{}), button_.size()); }

    bool contains_pointer() const
    {
        auto const point = QCursor::pos();
        return anchor().contains(point) || frameGeometry().contains(point);
    }

    void track_pointer()
    {
        if (!anchor().contains(QCursor::pos()))
        {
            hover_blocked_ = false;
            open_delay_.stop();
        }
        if (!isVisible() || contains_pointer())
        {
            close_delay_.stop();
        }
        else if (!close_delay_.isActive())
        {
            close_delay_.start();
        }
    }

    bool eventFilter(QObject* object, QEvent* event) override
    {
        if (object != &button_)
        {
            return QMenu::eventFilter(object, event);
        }
        switch (event->type())
        {
            case QEvent::Enter:
                if (!hover_blocked_ && !isVisible() && available_())
                {
                    open_delay_.start();
                }
                [[fallthrough]];
            case QEvent::Leave:
                track_pointer();
                break;
            case QEvent::Hide:
            case QEvent::EnabledChange:
                if (!button_.isVisible() || !button_.isEnabled())
                {
                    cancel();
                }
                break;
            case QEvent::KeyPress:
            {
                auto const key = static_cast<QKeyEvent*>(event)->key();
                if ((key == Qt::Key_Return || key == Qt::Key_Enter) && button_.isEnabled())
                {
                    button_.click();
                    return true;
                }
                break;
            }
            default:
                break;
        }
        return false;
    }

    bool event(QEvent* event) override
    {
        switch (event->type())
        {
            case QEvent::Enter:
            case QEvent::Leave:
            case QEvent::MouseMove:
                track_pointer();
                break;
            case QEvent::MouseButtonPress:
            case QEvent::MouseButtonRelease:
                if (anchor().contains(static_cast<QMouseEvent*>(event)->globalPosition().toPoint()))
                {
                    return true;
                }
                break;
            default:
                break;
        }
        return QMenu::event(event);
    }

    QToolButton& button_;
    std::function<bool()> available_;
    QTimer open_delay_;
    QTimer close_delay_;
    bool hover_blocked_ = false;
};

namespace
{

QIcon send_icon()
{
    auto const size = chat_theme::metrics().icon.toolbar_size();
    auto icon = svg_icon(u"send", themed("accent"), size);
    icon.addPixmap(svg_icon(u"send", themed("text_muted"), size).pixmap(size), QIcon::Disabled);
    return icon;
}

}

message_composer::message_composer(QWidget* parent,
                                   conversation_model const& rooms,
                                   message_model const& messages,
                                   contacts_panel const& contacts,
                                   voice_recorder& recorder,
                                   std::function<qint64(qint64)> history_floor)
    : QWidget(parent), rooms_(rooms), messages_(messages), contacts_(contacts), recorder_(recorder), history_floor_(std::move(history_floor))
{
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    layout->addWidget(create_reply_bar());
    speech_notice_ = new QLabel(this);
    speech_notice_->setObjectName(QStringLiteral("groupSpeechNotice"));
    speech_notice_->setWordWrap(true);
    speech_notice_->hide();
    layout->addWidget(speech_notice_);
    image_strip_ = new compose_images(this);
    layout->addWidget(image_strip_);
    connect(image_strip_,
            &compose_images::changed,
            this,
            [this]
            {
                if (image_strip_->images().isEmpty())
                {
                    images_.remove(conversation_);
                }
                else
                {
                    images_.insert(conversation_, image_strip_->images());
                }
                update_state();
            });
    speech_expiry_ = new QTimer(this);
    speech_expiry_->setSingleShot(true);
    connect(speech_expiry_, &QTimer::timeout, this, &message_composer::update_state);
    commands_ = new bot_commands(*this);
    layout->addWidget(commands_);
    layout->addWidget(create_input_bar());
    connect(commands_, &bot_commands::completed, this, [this](QString const& text)
    {
        if (!can_send())
            return;
        editor_->selectAll();
        editor_->insertPlainText(text);
        editor_->setFocus();
    });
    layout->addWidget(create_record_bar());

    draft_timer_ = new QTimer(this);
    draft_timer_->setSingleShot(true);
    draft_timer_->setInterval(300);
    connect(draft_timer_, &QTimer::timeout, this, &message_composer::save_active_draft);
    typing_idle_timer_ = new QTimer(this);
    typing_idle_timer_->setSingleShot(true);
    typing_idle_timer_->setInterval(3000);
    connect(typing_idle_timer_,
            &QTimer::timeout,
            this,
            [this]
            {
                if (can_send())
                {
                    emit typing_requested(conversation_, false);
                }
            });
    connect(editor_, &QPlainTextEdit::textChanged, this, &message_composer::text_changed);
    connect(send_button_, &QToolButton::clicked, this, &message_composer::send_current_message);
}

QWidget* message_composer::create_reply_bar()
{
    reply_bar_ = new QWidget(this);
    reply_bar_->setObjectName(QStringLiteral("replyBar"));
    reply_bar_->setAttribute(Qt::WA_StyledBackground);
    auto* reply_layout = new QHBoxLayout(reply_bar_);
    reply_layout->setContentsMargins(chat_theme::metrics().compose.reply_margins);
    reply_preview_ = new emoji_label(reply_bar_);
    reply_preview_->setObjectName(QStringLiteral("replyPreview"));
    cancel_reply_button_ = new QToolButton(reply_bar_);
    cancel_reply_button_->setObjectName(QStringLiteral("cancelReplyButton"));
    cancel_reply_button_->setAccessibleName(QStringLiteral("取消回复"));
    cancel_reply_button_->setToolTip(shortcut_tool_tip(QStringLiteral("取消回复"), Qt::Key_Escape));
    cancel_reply_button_->setIcon(
        svg_icon(QStringLiteral("close"), themed("text"), QSize(chat_theme::metrics().compose.reply_icon, chat_theme::metrics().compose.reply_icon)));
    cancel_reply_button_->setIconSize(QSize(chat_theme::metrics().compose.reply_icon, chat_theme::metrics().compose.reply_icon));
    cancel_reply_button_->setFixedSize(chat_theme::metrics().compose.reply_button, chat_theme::metrics().compose.reply_button);
    cancel_reply_button_->setCursor(Qt::PointingHandCursor);
    reply_layout->addWidget(reply_preview_, 1);
    reply_layout->addWidget(cancel_reply_button_);
    reply_bar_->hide();
    connect(cancel_reply_button_,
            &QToolButton::clicked,
            this,
            [this]
            {
                clear_reply();
                editor_->setFocus();
            });
    return reply_bar_;
}

QWidget* message_composer::create_input_bar()
{
    auto* input_bar = new QFrame(this);
    input_bar_ = input_bar;
    input_bar->setAcceptDrops(true);
    input_bar->installEventFilter(this);
    input_bar->hide();
    input_bar->setObjectName(QStringLiteral("inputBar"));
    auto* rows = new QBoxLayout(QBoxLayout::LeftToRight, input_bar);
    rows->setContentsMargins(chat_theme::metrics().compose.rows_margins);
    rows->setSpacing(chat_theme::metrics().compose.rows_spacing);
    auto* field_layout = new QHBoxLayout;
    field_layout->setSpacing(chat_theme::metrics().compose.field_spacing);
    auto* input_layout = new QHBoxLayout;
    input_layout->setSpacing(chat_theme::metrics().compose.input_spacing);
    editor_ = new QPlainTextEdit(input_bar);
    editor_->setObjectName(QStringLiteral("messageEdit"));
    editor_->setPlaceholderText(QStringLiteral("输入消息…"));
    editor_->setAccessibleName(QStringLiteral("消息输入"));
    editor_->setTabChangesFocus(true);
    editor_->setFixedHeight(chat_theme::metrics().compose.field_min_height);
    editor_->installEventFilter(this);
    editor_->viewport()->setAcceptDrops(true);
    editor_->setEnabled(false);
    new emoji_highlighter(editor_);
    field_layout->addWidget(editor_, 1, Qt::AlignVCenter);
    rows->addLayout(field_layout, 1);
    rows->addLayout(input_layout);
    auto const resize_editor = [this]
    {
        auto* document = editor_->document();
        qreal content = 0;
        qreal first_line = QFontMetricsF(editor_->font()).height();
        int lines = 0;
        for (auto block = document->begin(); block.isValid() && lines < 6; block = block.next())
        {
            document->documentLayout()->blockBoundingRect(block);
            auto* text = block.layout();
            for (int row = 0; row < text->lineCount() && lines < 6; ++row, ++lines)
            {
                auto const line = text->lineAt(row);
                auto const line_height = line.height() + qMin(0, qCeil(line.leading()));
                first_line = lines == 0 ? line_height : first_line;
                content += line_height;
            }
        }
        auto const minimum = chat_theme::metrics().compose.field_min_height;
        auto const frame = 2 * editor_->frameWidth();
        auto const centered = std::max<qreal>(0, (minimum - frame - 1 - first_line) / 2);
        if (std::abs(document->documentMargin() - centered) > 0.01)
        {
            document->setDocumentMargin(centered);
        }
        editor_->setFixedHeight(qMax(minimum, qCeil(2 * centered + 1 + content) + frame));
    };
    connect(editor_->document()->documentLayout(), &QAbstractTextDocumentLayout::documentSizeChanged, this, resize_editor, Qt::QueuedConnection);
    connect(editor_, &QPlainTextEdit::updateRequest, this, resize_editor, Qt::QueuedConnection);
    attachment_button_ = new QToolButton(input_bar);
    attachment_button_->setObjectName(QStringLiteral("sendAttachmentButton"));
    attachment_button_->setAccessibleName(QStringLiteral("选择文件"));
    attachment_button_->setToolTip(QStringLiteral("选择文件"));
    attachment_button_->setIcon(svg_icon(u"attach", themed("toolbar_icon"), chat_theme::metrics().icon.toolbar_size()));
    attachment_button_->setIconSize(chat_theme::metrics().icon.toolbar_size());
    attachment_button_->setToolButtonStyle(Qt::ToolButtonIconOnly);
    attachment_button_->setFixedSize(chat_theme::metrics().compose.button_width, chat_theme::metrics().compose.button_height);
    attachment_button_->setEnabled(false);
    field_layout->insertWidget(0, attachment_button_, 0, Qt::AlignVCenter);
    setup_attachment_menu();
    input_layout->addStretch();
    auto make_button = [input_bar](QString const& name, QStringView icon, QString const& label)
    {
        auto* button = new QToolButton(input_bar);
        button->setObjectName(name);
        button->setAccessibleName(label);
        button->setToolTip(label);
        button->setIcon(svg_icon(icon, themed("toolbar_icon"), chat_theme::metrics().icon.toolbar_size()));
        button->setIconSize(chat_theme::metrics().icon.toolbar_size());
        button->setToolButtonStyle(Qt::ToolButtonIconOnly);
        button->setFixedSize(chat_theme::metrics().compose.button_width, chat_theme::metrics().compose.button_height);
        button->setCursor(Qt::PointingHandCursor);
        button->setEnabled(false);
        return button;
    };
    screenshot_button_ = make_button(QStringLiteral("screenshotButton"), u"screenshot", QStringLiteral("截图"));
    input_layout->addWidget(screenshot_button_, 0, Qt::AlignVCenter);
    connect(screenshot_button_, &QToolButton::clicked, this, &message_composer::screenshot_requested);
    mention_button_ = make_button(QStringLiteral("mentionMemberButton"), u"at", QStringLiteral("提及成员"));
    input_layout->addWidget(mention_button_, 0, Qt::AlignVCenter);
    mention_all_button_ = new QToolButton(input_bar);
    mention_all_button_->setProperty("composeText", true);
    mention_all_button_->setCheckable(true);
    mention_all_button_->setText(QStringLiteral("@所有人 ×"));
    mention_all_button_->setObjectName(QStringLiteral("mentionAllTag"));
    input_layout->addWidget(mention_all_button_, 0, Qt::AlignVCenter);
    mention_all_button_->hide();
    connect(mention_all_button_, &QToolButton::toggled, mention_all_button_, &QWidget::setVisible);
    connect(mention_all_button_, &QToolButton::toggled, this, &message_composer::draft_edited);
    setup_mention_menu();
    markdown_button_ = new QToolButton(input_bar);
    markdown_button_->setProperty("composeText", true);
    markdown_button_->setObjectName(QStringLiteral("markdownButton"));
    markdown_button_->setText(QStringLiteral("MD"));
    markdown_button_->setToolTip(QStringLiteral("使用 Markdown 格式发送"));
    markdown_button_->setCheckable(true);
    markdown_button_->setFixedSize(chat_theme::metrics().compose.button_width, chat_theme::metrics().compose.button_height);
    input_layout->addWidget(markdown_button_, 0, Qt::AlignVCenter);
    connect(markdown_button_, &QToolButton::toggled, this, &message_composer::draft_edited);
    emoji_button_ = make_button(QStringLiteral("emojiButton"), u"emoji", QStringLiteral("表情"));
    input_layout->addWidget(emoji_button_, 0, Qt::AlignVCenter);
    connect(emoji_button_, &QToolButton::clicked, this, &message_composer::show_emoji_picker);
    send_button_ = new QToolButton(input_bar);
    send_button_->setObjectName(QStringLiteral("sendButton"));
    send_button_->setIcon(send_icon());
    send_button_->setIconSize(chat_theme::metrics().icon.toolbar_size());
    send_button_->setAccessibleName(QStringLiteral("发送消息"));
    send_button_->setToolTip(shortcut_tool_tip(QStringLiteral("发送消息"), Qt::Key_Enter));
    send_button_->setFixedSize(chat_theme::metrics().compose.button_width, chat_theme::metrics().compose.button_height);
    send_button_->setEnabled(false);
    send_button_->setCursor(Qt::PointingHandCursor);
    input_layout->addWidget(send_button_, 0, Qt::AlignVCenter);
    voice_button_ = make_button(QStringLiteral("voiceButton"), u"mic", QStringLiteral("录制语音"));
    input_layout->addWidget(voice_button_, 0, Qt::AlignVCenter);
    connect(voice_button_, &QToolButton::clicked, this, &message_composer::start_recording);
    return input_bar;
}

voice_record_bar* message_composer::create_record_bar()
{
    record_bar_ = new voice_record_bar(send_icon(), this);
    record_bar_->hide();
    connect(record_bar_, &voice_record_bar::cancel_requested, this, [this] { stop_recording(false); });
    connect(record_bar_, &voice_record_bar::send_requested, this, [this] { stop_recording(true); });
    connect(&recorder_, &voice_recorder::started, this, [this] { show_recording(recording_.has_value()); });
    connect(&recorder_, &voice_recorder::elapsed, record_bar_, &voice_record_bar::set_elapsed);
    connect(&recorder_,
            &voice_recorder::recorded,
            this,
            [this](QString path, voice_data voice)
            {
                auto const target = std::exchange(recording_, std::nullopt);
                show_recording(false);
                if (target)
                {
                    emit voice_send_requested(target->conversation, target->client_id, std::move(path), std::move(voice));
                }
            });
    connect(&recorder_,
            &voice_recorder::failed,
            this,
            [this](QString message)
            {
                recording_.reset();
                show_recording(false);
                emit notice(std::move(message));
            });
    return record_bar_;
}

void message_composer::start_recording()
{
    if (recording_ || recorder_.busy() || !can_send())
    {
        return;
    }
    auto const client_id = chat::client::new_client_id();
    auto path = voice_recording_path(client_id);
    if (!path)
    {
        emit notice(path.error());
        return;
    }
    stop_typing();
    recording_ = recording_target{conversation_, client_id};
    recorder_.start(std::move(*path));
}

void message_composer::stop_recording(bool send)
{
    if (!recording_)
    {
        return;
    }
    if (send)
    {
        recorder_.finish();
    }
    else
    {
        recording_.reset();
        recorder_.cancel();
    }
    show_recording(false);
}

void message_composer::show_recording(bool visible)
{
    record_bar_->set_elapsed(0);
    record_bar_->setVisible(visible);
    input_bar_->setVisible(!visible && conversation_ > 0);
    if (visible)
    {
        record_bar_->setFocus(Qt::OtherFocusReason);
    }
    else if (conversation_ > 0)
    {
        editor_->setFocus(Qt::OtherFocusReason);
    }
}

void message_composer::setup_attachment_menu()
{
    attachment_menu_ = new attachment_menu(*attachment_button_, [this] { return group_ && can_send(); });
    style_menu_icons(*attachment_menu_, chat_theme::metrics().icon.menu);
    auto* file = attachment_menu_->addAction(QStringLiteral("文件"),
                                             this,
                                             [this]
                                             {
                                                 if (can_send())
                                                 {
                                                     emit attachment_requested(conversation_);
                                                 }
                                             });
    auto* poll = attachment_menu_->addAction(QStringLiteral("投票"),
                                             this,
                                             [this]
                                             {
                                                 if (group_ && can_send())
                                                 {
                                                     emit poll_requested(conversation_);
                                                 }
                                             });
    poll->setObjectName(QStringLiteral("createPollAction"));
    auto* topic = attachment_menu_->addAction(QStringLiteral("发起话题"), this, [this]
    {
        auto const current = room();
        if (!current || !current->group())
            return;
        bool accepted = false;
        QString title;
        do
        {
            title = prompt_text(this, QStringLiteral("发起话题"), QStringLiteral("输入 1 至 100 个字符的标题，将以「# 标题」发到群里"), title, accepted).trimmed();
            if (!accepted || current->id != conversation_ || !can_send())
                return;
        } while (title.isEmpty() || title.toUcs4().size() > 100);
        send_preserving_draft(0, QStringLiteral("# ") + title);
    });
    topic->setObjectName(QStringLiteral("createThreadAction"));
    connect(attachment_menu_, &QMenu::aboutToShow, topic, [this, topic]
    {
        auto const current = room();
        topic->setVisible(current && current->group());
    });
    auto update_icons = [file, poll, topic]
    {
        topic->setIcon(svg_icon(u"reply", themed("text_secondary")));
        file->setIcon(svg_icon(u"attach", themed("text_secondary"), {chat_theme::metrics().icon.menu, chat_theme::metrics().icon.menu}));
        poll->setIcon(svg_icon(u"poll", themed("text_secondary"), {chat_theme::metrics().icon.menu, chat_theme::metrics().icon.menu}));
    };
    update_icons();
    connect(&theme_manager::instance(), &theme_manager::changed, attachment_menu_, update_icons);
    connect(attachment_menu_, &QMenu::aboutToHide, this, &message_composer::popup_closed);
    connect(attachment_button_,
            &QToolButton::clicked,
            this,
            [this]
            {
                if (group_)
                {
                    attachment_menu_->show_at_button();
                }
                else if (can_send())
                {
                    emit attachment_requested(conversation_);
                }
            });
}

void message_composer::setup_mention_menu()
{
    auto* candidates = new QMenu(mention_button_);
    mention_button_->setMenu(candidates);
    mention_button_->setPopupMode(QToolButton::InstantPopup);
    connect(candidates,
            &QMenu::aboutToShow,
            this,
            [this, candidates]
            {
                candidates->clear();
                if (messages_.can_manage_group())
                {
                    auto* all = candidates->addAction(QStringLiteral("@所有人"));
                    connect(all,
                            &QAction::triggered,
                            this,
                            [this, room = conversation_]
                            {
                                if (room == conversation_ && can_send() && messages_.can_manage_group())
                                {
                                    mention_all_button_->setChecked(true);
                                }
                            });
                }
                auto const shown = [this](member_data const& member)
                { return user_display_name(member.username, member.nickname, contacts_.remark(member.id)); };
                auto members = messages_.members();
                std::ranges::stable_sort(members, natural_less, shown);
                for (auto const& member : members)
                {
                    if (member.id == self_user_)
                    {
                        continue;
                    }
                    auto const name = shown(member);
                    auto const mention = member.username.startsWith(QStringLiteral("bot@")) ? member.username.mid(4) : member.username;
                    auto* action = candidates->addAction(name == mention ? name : QStringLiteral("%1 (@%2)").arg(name, mention));
                    connect(action,
                            &QAction::triggered,
                            this,
                            [this, id = member.id, room = conversation_]
                            {
                                auto const& members = messages_.members();
                                auto it = std::ranges::find(members, id, &member_data::id);
                                if (conversation_ != room || it == members.end() || !can_send())
                                {
                                    return;
                                }
                                if (it->username.startsWith(QStringLiteral("bot@")))
                                {
                                    editor_->moveCursor(QTextCursor::Start);
                                    editor_->insertPlainText(QStringLiteral("@") + it->username.mid(4) + QStringLiteral(" "));
                                    editor_->moveCursor(QTextCursor::End);
                                    editor_->setFocus();
                                    return;
                                }
                                auto cursor = editor_->textCursor();
                                auto prefix = cursor.selectionStart() > 0 && !cursor.document()->characterAt(cursor.selectionStart() - 1).isSpace()
                                                  ? QStringLiteral(" @")
                                                  : QStringLiteral("@");
                                editor_->insertPlainText(prefix + it->username + QStringLiteral(" "));
                                editor_->setFocus();
                            });
                }
            });
}

void message_composer::show_emoji_picker()
{
    if (!can_queue_text())
    {
        return;
    }
    auto* picker = new emoji_panel(this);
    connect(picker, &QObject::destroyed, this, &message_composer::popup_closed);
    connect(picker,
            &emoji_panel::chosen,
            this,
            [this](QString const& text)
            {
                if (can_send())
                {
                    editor_->insertPlainText(text);
                    editor_->setFocus();
                }
            });
    picker->adjustSize();
    auto const anchor = emoji_button_->mapToGlobal(QPoint(emoji_button_->width(), 0));
    picker->move(anchor.x() - picker->width(), anchor.y() - picker->height() - 6);
    picker->show();
}

std::optional<conversation_data> message_composer::room() const
{
    if (auto const* item = rooms_.conversation_at(rooms_.index_for_conversation(conversation_)))
    {
        return *item;
    }
    return std::nullopt;
}

bool message_composer::can_queue_text() const
{
    auto const item = room();
    return item && !item->speech_blocked();
}

bool message_composer::can_send() const { return connection_available_ && can_queue_text(); }

QList<QWidget*> message_composer::drop_targets() const { return {input_bar_, editor_->viewport()}; }

void message_composer::set_focus_proxy_for(QWidget& widget) const { widget.setFocusProxy(editor_); }

void message_composer::focus_editor() { editor_->setFocus(Qt::OtherFocusReason); }

void message_composer::close_popups() { attachment_menu_->cancel(); }

void message_composer::reset(qint64 self_user)
{
    self_user_ = self_user;
    draft_timer_->stop();
    drafts_.clear();
    images_.clear();
    saving_text_.reset();
    leave();
}

void message_composer::open(qint64 conversation, bool group)
{
    if (conversation != conversation_)
    {
        stop_recording(false);
    }
    conversation_ = conversation;
    group_ = group;
    apply_draft();
    show_images();
}

void message_composer::leave()
{
    stop_recording(false);
    conversation_ = 0;
    group_ = false;
    reset_reply();
    editor_->clear();
    show_images();
    update_state();
}

void message_composer::set_connection_available(bool available)
{
    connection_available_ = available;
    if (available)
    {
        load_draft_reply();
    }
}

void message_composer::refresh_theme()
{
    cancel_reply_button_->setIcon(
        svg_icon(QStringLiteral("close"), themed("text"), QSize(chat_theme::metrics().compose.reply_icon, chat_theme::metrics().compose.reply_icon)));
    send_button_->setIcon(send_icon());
    voice_button_->setIcon(svg_icon(u"mic", themed("toolbar_icon"), chat_theme::metrics().icon.toolbar_size()));
    record_bar_->refresh_theme(send_icon());
    attachment_button_->setIcon(svg_icon(u"attach", themed("toolbar_icon"), chat_theme::metrics().icon.toolbar_size()));
    screenshot_button_->setIcon(svg_icon(u"screenshot", themed("toolbar_icon"), chat_theme::metrics().icon.toolbar_size()));
    mention_button_->setIcon(svg_icon(u"at", themed("toolbar_icon"), chat_theme::metrics().icon.toolbar_size()));
    image_strip_->refresh_theme();
    emoji_button_->setIcon(svg_icon(u"emoji", themed("toolbar_icon"), chat_theme::metrics().icon.toolbar_size()));
    for (auto* button : {attachment_button_, screenshot_button_, mention_button_, emoji_button_, send_button_, voice_button_})
    {
        button->setIconSize(chat_theme::metrics().icon.toolbar_size());
    }
}

void message_composer::update_state()
{
    auto const item = room();
    auto const subscriber = item && item->subscriber();
    input_bar_->setVisible(!subscriber && conversation_ > 0 && (!record_bar_ || record_bar_->isHidden()));
    auto const blocked = item && item->speech_blocked();
    auto const allowed = connection_available_ && item && !blocked;
    auto const peer_blocked = item && item->peer_blocked;
    editor_->setEnabled(item.has_value() && !peer_blocked && !subscriber);
    speech_expiry_->stop();
    if (subscriber)
    {
        speech_notice_->setText(item->speech_block_reason());
    }
    else if (peer_blocked)
    {
        speech_notice_->setText(QStringLiteral("已拉黑对方，无法发送消息。可在对方资料页或“设置 › 黑名单”中取消拉黑"));
    }
    else if (blocked)
    {
        speech_notice_->setText(item->group_muted ? QStringLiteral("群聊已开启全员禁言")
                                : item->speech_until < 0
                                    ? QStringLiteral("你已被永久禁言")
                                    : QStringLiteral("你已被禁言至 %1")
                                          .arg(QDateTime::fromMSecsSinceEpoch(item->speech_until).toString(QStringLiteral("MM-dd HH:mm:ss"))));
        if (!item->group_muted && item->speech_until > 0)
        {
            auto const delay = std::clamp<qint64>(item->speech_until - item->server_now(), 1, std::numeric_limits<int>::max());
            speech_expiry_->start(static_cast<int>(delay));
        }
    }
    speech_notice_->setVisible(blocked);
    auto const has_images = images_.contains(conversation_);
    auto const empty = !has_images && editor_->toPlainText().isEmpty();
    send_button_->setEnabled(item && !blocked && !saving_text_ && !empty && (!reply_to_ || !reply_bar_->isHidden()));
    send_button_->setVisible(!empty);
    voice_button_->setVisible(empty);
    voice_button_->setEnabled(allowed);
    if (recording_ && !allowed)
    {
        stop_recording(false);
        emit notice(QStringLiteral("当前会话暂时无法发送语音，录音已取消"));
    }
    attachment_button_->setEnabled(allowed);
    screenshot_button_->setEnabled(allowed);
    auto const attachment_label = group_ ? QStringLiteral("附件") : QStringLiteral("选择文件");
    attachment_button_->setAccessibleName(attachment_label);
    attachment_button_->setToolTip(attachment_label);
    if (!group_ || !allowed)
    {
        close_popups();
    }
    emit poll_availability_changed(conversation_, group_ && allowed);
    mention_button_->setVisible(item && item->group());
    mention_button_->setEnabled(allowed);
    emoji_button_->setEnabled(item && !blocked);
    bool const direct_bot = item && item->direct() && item->username.startsWith(QStringLiteral("bot@"));
    editor_->setPlaceholderText(peer_blocked ? QStringLiteral("已拉黑对方") :
                                direct_bot ? QStringLiteral("输入消息，或按 / 查看指令") : QStringLiteral("输入消息…"));
    QStringList aliases;
    bool replying = false;
    auto const text = allowed && !input_bar_->isHidden() && editor_->document()->characterCount() <= 49 ? editor_->toPlainText() : QString{};
    if (item && item->group() && text.contains(u'/'))
    {
        auto const author = reply_to_ ? quote(reply_to_).from : 0;
        for (auto const& member : messages_.members())
        {
            if (member.username.startsWith(QStringLiteral("bot@")))
            {
                aliases.append(member.username.mid(4));
                replying |= author == member.id;
            }
        }
    }
    commands_->suggest(text, direct_bot, replying, aliases);
    if (!allowed)
    {
        typing_idle_timer_->stop();
    }
}

void message_composer::text_changed()
{
    draft_edited();
    update_state();
    if (!can_send())
    {
        return;
    }
    if (editor_->toPlainText().isEmpty())
    {
        stop_typing();
        return;
    }
    if (!typing_idle_timer_->isActive() || last_typing_sent_.elapsed() >= 2000)
    {
        last_typing_sent_.start();
        emit typing_requested(conversation_, true);
    }
    typing_idle_timer_->start();
}

void message_composer::stop_typing()
{
    if (typing_idle_timer_->isActive())
    {
        typing_idle_timer_->stop();
        if (can_send())
        {
            emit typing_requested(conversation_, false);
        }
    }
}

void message_composer::set_control_enter_send(bool enabled)
{
    control_enter_send_ = enabled;
    send_button_->setToolTip(
        shortcut_tool_tip(QStringLiteral("发送消息"), enabled ? QKeySequence(Qt::CTRL | Qt::Key_Enter) : QKeySequence(Qt::Key_Enter)));
    editor_->setAccessibleDescription(enabled ? QStringLiteral("Ctrl+Enter 发送；Enter 或 Shift+Enter 换行")
                                              : QStringLiteral("Enter 发送；Shift+Enter 换行"));
}

void message_composer::add_image(QImage image)
{
    if (conversation_ <= 0 || image.isNull())
    {
        return;
    }
    auto& images = images_[conversation_];
    if (images.size() >= compose_images::kMaxImages)
    {
        emit status(QStringLiteral("一次最多发送 %1 张图片").arg(compose_images::kMaxImages));
        return;
    }
    images.push_back(std::move(image));
    show_images();
    update_state();
    focus_editor();
}

void message_composer::show_images() { image_strip_->set_images(images_.value(conversation_)); }

bool message_composer::send_images()
{
    auto const images = images_.value(conversation_);
    if (images.isEmpty())
    {
        return false;
    }
    if (!can_send())
    {
        emit status(QStringLiteral("当前会话暂时无法发送图片"));
        return true;
    }
    auto const text = editor_->toPlainText();
    auto const caption =
        !text.isEmpty() && !markdown_button_->isChecked() && !mention_all_button_->isChecked() && chat::valid_caption(text.toStdString());
    images_.remove(conversation_);
    show_images();
    emit images_send_requested(conversation_, images, caption ? text : QString{});
    if (caption)
    {
        editor_->clear();
        update_state();
        return true;
    }
    return text.isEmpty();
}

void message_composer::send_preserving_draft(qint64 message, QString command)
{
    if (!can_send() || saving_text_)
    {
        return;
    }
    auto const id = chat::client::new_client_id();
    saving_text_ = text_save{id, conversation_, 0, true};
    update_state();
    emit send_message_requested(conversation_, std::move(command), message, id, 0, {});
}

void message_composer::send_current_message()
{
    if (saving_text_ || (reply_to_ && reply_bar_->isHidden()) || send_images())
    {
        update_state();
        return;
    }
    auto text = editor_->toPlainText();
    if (!can_queue_text() || saving_text_ || text.isEmpty() || (reply_to_ && reply_bar_->isHidden()))
    {
        return;
    }
    flush_draft();
    auto const id = chat::client::new_client_id();
    auto const revision = drafts_.value(conversation_).revision;
    saving_text_ = text_save{id, conversation_, revision};
    update_state();
    emit send_message_requested(conversation_, std::move(text), reply_to_, id, revision, drafts_.value(conversation_).options);
}

void message_composer::draft_edited()
{
    if (conversation_ <= 0 || self_user_ <= 0)
    {
        return;
    }
    draft value{editor_->toPlainText(), reply_to_, 0, {markdown_button_->isChecked(), mention_all_button_->isChecked()}};
    auto const current = drafts_.value(conversation_);
    if (value.text == current.text && value.reply == current.reply && value.options == current.options)
    {
        return;
    }
    value.revision = chat::client::new_client_id();
    drafts_.insert(conversation_, std::move(value));
    draft_timer_->start();
}

void message_composer::flush_draft()
{
    if (!draft_timer_->isActive())
    {
        return;
    }
    draft_timer_->stop();
    save_active_draft();
}

void message_composer::save_active_draft()
{
    auto const value = drafts_.value(conversation_);
    if (value.revision && conversation_ > 0 && self_user_ > 0)
    {
        emit draft_save_requested(self_user_, conversation_, value.revision, value.reply, value.text, value.options);
    }
}

void message_composer::apply_draft()
{
    auto const value = drafts_.value(conversation_);
    QSignalBlocker format_blocker(markdown_button_);
    markdown_button_->setChecked(value.options.markdown);
    QSignalBlocker all_blocker(mention_all_button_);
    mention_all_button_->setChecked(value.options.mention_all);
    mention_all_button_->setVisible(value.options.mention_all);
    reset_reply(value.reply);
    QSignalBlocker const blocker(editor_);
    editor_->setPlainText(value.text);
    editor_->moveCursor(QTextCursor::End);
}

void message_composer::restore_drafts(qint64 user, std::vector<chat::compose_draft> const& values)
{
    if (user != self_user_)
    {
        return;
    }
    for (auto const& value : values)
    {
        if (!drafts_.contains(value.conversation))
        {
            drafts_.insert(value.conversation, {QString::fromStdString(value.text), value.reply, value.revision, value.options});
            if (value.conversation == conversation_)
            {
                apply_draft();
                load_draft_reply();
                update_state();
            }
        }
    }
}

void message_composer::apply_synced_draft(chat::compose_draft const& value)
{
    if (self_user_ <= 0 || value.conversation <= 0)
    {
        return;
    }
    auto const active = value.conversation == conversation_;
    if (active && (draft_timer_->isActive() || (saving_text_ && saving_text_->draft_conversation == value.conversation)))
    {
        return;
    }
    if (value.text.empty() && !value.reply && !value.options.markdown && !value.options.mention_all)
    {
        drafts_.remove(value.conversation);
    }
    else
    {
        drafts_.insert(value.conversation, {QString::fromStdString(value.text), value.reply, value.revision, value.options});
    }
    if (active)
    {
        apply_draft();
        load_draft_reply();
        update_state();
    }
}

void message_composer::add_unlisted_drafts(QMenu& menu, std::function<bool(qint64)> const& listed)
{
    for (auto it = drafts_.cbegin(); it != drafts_.cend(); ++it)
    {
        if (it->text.isEmpty() || listed(it.key()))
        {
            continue;
        }
        auto* actions = menu.addMenu(QStringLiteral("草稿 · ") + grapheme_prefix(it->text, 40));
        auto const id = it.key();
        connect(actions->addAction(QStringLiteral("复制")),
                &QAction::triggered,
                this,
                [this, id] { QGuiApplication::clipboard()->setText(drafts_.value(id).text); });
        connect(actions->addAction(QStringLiteral("删除草稿")),
                &QAction::triggered,
                this,
                [this, id]
                {
                    auto const owner = self_user_;
                    auto const revision = drafts_.value(id).revision;
                    if (!confirm_action(this,
                                        QStringLiteral("删除草稿"),
                                        QStringLiteral("删除该会话的草稿？其他登录设备上的这份草稿也会删除，已发送的消息会保留。"),
                                        QStringLiteral("删除草稿")) ||
                        owner != self_user_ || !drafts_.contains(id) || drafts_.value(id).revision != revision)
                    {
                        return;
                    }
                    drafts_.remove(id);
                    emit draft_save_requested(self_user_, id, chat::client::new_client_id(), 0, {}, {});
                });
    }
}

void message_composer::load_draft_reply()
{
    if (!reply_to_ || conversation_ <= 0 || reply_snapshot_.id == reply_to_)
    {
        return;
    }
    if (reply_to_ <= history_floor_(conversation_))
    {
        discard_draft_reply(conversation_, reply_to_);
    }
    else if (connection_available_)
    {
        emit draft_reply_requested(conversation_, reply_to_, ++draft_reply_request_);
    }
    else if (auto known = quote(reply_to_); !known.username.isEmpty())
    {
        show_reply(std::move(known));
    }
    else
    {
        reply_preview_->setText(QStringLiteral("回复一条消息"));
        reply_bar_->show();
    }
}

void message_composer::validate_draft_reply(qint64 conversation, qint64 anchor, qint64 revision, message_data const& message, bool unavailable)
{
    if (conversation != conversation_ || reply_to_ != anchor || draft_reply_request_ != revision)
    {
        return;
    }
    if (unavailable || anchor <= history_floor_(conversation))
    {
        discard_draft_reply(conversation, anchor, true);
        return;
    }
    show_reply({message.id, message.username, grapheme_prefix(message.text, 160), message.edited_at, message.deleted, message.from});
}

void message_composer::reset_reply(qint64 reply)
{
    ++draft_reply_request_;
    reply_to_ = reply;
    reply_snapshot_ = {};
    reply_bar_->hide();
}

void message_composer::clear_reply()
{
    reset_reply();
    draft_edited();
}

void message_composer::reply_to(qint64 message)
{
    auto const target = quote(message);
    if (target.deleted)
    {
        return;
    }
    reset_reply(message);
    draft_edited();
    if (target.username.isEmpty())
        load_draft_reply();
    else
        show_reply(target);
    editor_->setFocus();
}

void message_composer::show_reply(quoted_message_data reply)
{
    if (!reply.id || reply.id != reply_to_ || reply.deleted)
    {
        return;
    }
    auto const existing = quote(reply.id);
    if (existing.deleted)
    {
        discard_draft_reply(conversation_, reply.id, true);
        return;
    }
    if (existing.edited_at > reply.edited_at)
    {
        reply = existing;
    }
    if (reply_snapshot_.id == reply.id && reply_snapshot_.edited_at >= reply.edited_at)
    {
        return;
    }
    reply_snapshot_ = std::move(reply);
    reply_preview_->setText(QStringLiteral("回复 %1：%2").arg(reply_snapshot_.username, grapheme_prefix(reply_snapshot_.text, 80)));
    reply_bar_->show();
    update_state();
}

void message_composer::discard_draft_reply(qint64 conversation, qint64 through, bool exact)
{
    auto value = drafts_.find(conversation);
    if (value == drafts_.end() || !value->reply || (exact ? value->reply != through : value->reply > through))
    {
        return;
    }
    value->reply = 0;
    value->revision = chat::client::new_client_id();
    if (conversation == conversation_)
    {
        reset_reply();
        draft_timer_->stop();
        update_state();
    }
    emit draft_save_requested(self_user_, conversation, value->revision, 0, value->text, value->options);
}

void message_composer::finish_text_save(qint64 client_id, QString error)
{
    if (!saving_text_ || saving_text_->client_id != client_id)
    {
        return;
    }
    auto const saved = *saving_text_;
    saving_text_.reset();
    if (!error.isEmpty())
    {
        emit notice(std::move(error));
    }
    else
    {
        emit text_saved(saved.draft_conversation);
        if (saved.preserve_draft || drafts_.value(saved.draft_conversation).revision != saved.revision)
        {
            update_state();
            return;
        }
        drafts_.remove(saved.draft_conversation);
        if (saved.draft_conversation == conversation_)
        {
            stop_typing();
            apply_draft();
        }
    }
    update_state();
}

quoted_message_data message_composer::quote(qint64 message) const
{
    if (message <= 0)
    {
        return {};
    }
    if (auto index = messages_.message_index(message); index.isValid())
    {
        auto const revision = index.data(message_model::kEditedAtRole).toLongLong();
        auto const deleted = index.data(message_model::kDeletedRole).toBool();
        if (!deleted && reply_snapshot_.id == message && reply_snapshot_.edited_at >= revision)
        {
            return reply_snapshot_;
        }
        if (auto const voice = index.data(message_model::kVoiceRole); voice.isValid())
        {
            return {message,
                    index.data(message_model::kSenderNameRole).toString(),
                    voice_label(voice.value<voice_data>().duration_ms),
                    revision,
                    deleted,
                    index.data(message_model::kFromRole).toLongLong()};
        }
        return {message,
                index.data(message_model::kSenderNameRole).toString(),
                grapheme_prefix(index.data(message_model::kAttachmentNameRole).toString().isEmpty()
                                    ? index.data(message_model::kTextRole).toString()
                                    : index.data(message_model::kAttachmentNameRole).toString(),
                                160),
                revision,
                deleted,
                index.data(message_model::kFromRole).toLongLong()};
    }
    return reply_snapshot_.id == message ? reply_snapshot_ : quoted_message_data{message, {}, {}, 0, false};
}

void message_composer::update_author(qint64 user, QString const& name)
{
    if (reply_snapshot_.from == user)
    {
        reply_snapshot_.username = name;
        reply_preview_->setText(QStringLiteral("回复 %1：%2").arg(name, grapheme_prefix(reply_snapshot_.text, 80)));
    }
}

void message_composer::update_message(message_data const& message)
{
    if (reply_to_ == message.id)
    {
        show_reply({message.id, message.username, grapheme_prefix(message.text, 160), message.edited_at, message.deleted, message.from});
    }
}

bool message_composer::paste_image()
{
    auto const* mime = QGuiApplication::clipboard()->mimeData();
    if (mime == nullptr)
    {
        return false;
    }
    QStringList paths;
    for (auto const& url : mime->urls())
    {
        auto const path = local_file_path(url);
        auto const suffix = QFileInfo(path).suffix().toLower();
        if (suffix != QStringLiteral("png") && suffix != QStringLiteral("jpg") && suffix != QStringLiteral("jpeg"))
        {
            paths.clear();
            break;
        }
        paths.push_back(path);
    }
    if (!paths.isEmpty())
    {
        emit files_pasted(paths);
        return true;
    }
    if (!(mime->hasImage() || mime->hasFormat(QStringLiteral("image/png")) || mime->hasFormat(QStringLiteral("image/jpeg"))))
    {
        return false;
    }
    if (!can_queue_text())
    {
        emit status(QStringLiteral("当前会话暂时无法发送图片"));
        return true;
    }
    auto image = qvariant_cast<QImage>(mime->imageData());
    if (image.isNull())
    {
        for (auto const& format : {QStringLiteral("image/png"), QStringLiteral("image/jpeg")})
        {
            if (mime->hasFormat(format))
            {
                image = QImage::fromData(mime->data(format));
                if (!image.isNull())
                {
                    break;
                }
            }
        }
    }
    if (image.isNull())
    {
        emit status(QStringLiteral("无法读取剪贴板图片"));
        return true;
    }
    add_image(std::move(image));
    return true;
}

bool message_composer::eventFilter(QObject* object, QEvent* event)
{
    if (object == input_bar_ && (event->type() == QEvent::Resize || event->type() == QEvent::LayoutRequest))
    {
        auto* rows = static_cast<QBoxLayout*>(input_bar_->layout());
        auto const margins = rows->contentsMargins();
        auto const required =
            margins.left() + rows->itemAt(0)->minimumSize().width() + rows->spacing() + rows->itemAt(1)->minimumSize().width() + margins.right();
        rows->setDirection(required > input_bar_->contentsRect().width() ? QBoxLayout::TopToBottom : QBoxLayout::LeftToRight);
    }
    if (object != editor_)
    {
        return QWidget::eventFilter(object, event);
    }
    if (event->type() == QEvent::FocusOut && static_cast<QFocusEvent*>(event)->reason() == Qt::PopupFocusReason)
    {
        auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget());
        if (menu && (menu->parentWidget() == editor_ || menu->parentWidget() == editor_->viewport()))
        {
            connect(menu, &QMenu::aboutToHide, this, &message_composer::popup_closed);
        }
    }
    if (event->type() != QEvent::KeyPress)
    {
        return QWidget::eventFilter(object, event);
    }
    auto* key = static_cast<QKeyEvent*>(event);
    if (key->key() == Qt::Key_Tab && key->modifiers() == Qt::NoModifier && commands_->complete())
        return true;
    if (key->matches(QKeySequence::Paste) && paste_image())
    {
        return true;
    }
    if (key->modifiers() == Qt::NoModifier && key->key() == Qt::Key_Escape && reply_to_)
    {
        clear_reply();
        return true;
    }
    if (key->modifiers() == Qt::NoModifier && key->key() == Qt::Key_Up && !reply_to_ && editor_->document()->isEmpty())
    {
        emit edit_last_requested();
        return true;
    }
    if (key->modifiers() == Qt::NoModifier && (key->key() == Qt::Key_PageUp || key->key() == Qt::Key_PageDown) && scroll_target_)
    {
        return QCoreApplication::sendEvent(scroll_target_, key);
    }
    if (key->key() == Qt::Key_Return || key->key() == Qt::Key_Enter)
    {
        if (!editor_->textCursor().block().layout()->preeditAreaText().isEmpty())
        {
            QGuiApplication::inputMethod()->commit();
            return true;
        }
        auto const modifiers = key->modifiers();
        if (!(modifiers & (Qt::ShiftModifier | Qt::AltModifier | Qt::MetaModifier)) && (!control_enter_send_ || (modifiers & Qt::ControlModifier)))
        {
            send_current_message();
            return true;
        }
    }
    return QWidget::eventFilter(object, event);
}
