#include "chat_widget.hpp"

#include <optional>
#include <utility>

#include <QDialog>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QTextDocument>
#include <QVBoxLayout>

#include <chat/text.hpp>

#include "client_bridge.hpp"
#include "publish_dialog.hpp"
#include <QClipboard>
#include <QGuiApplication>
#include "theme.hpp"

namespace
{
class channel_dialog final : public QDialog
{
   public:
    channel_dialog(chat_widget& host, client_bridge& client, std::optional<conversation_data> const& focus)
        : QDialog(&host), client_(client), user_(host.self_user())
    {
        setObjectName(QStringLiteral("channelDialog"));
        setWindowTitle(focus ? QStringLiteral("频道信息") : QStringLiteral("公开频道"));
        auto* layout = new QVBoxLayout(this);
        layout->setSpacing(chat_theme::metrics().dialog.spacing);
        frame_dialog(*this);
        auto* introduction = new QLabel(QStringLiteral("只有频道所有者可以发布消息。订阅后可查看全部历史。"));
        introduction->setWordWrap(true);
        layout->addWidget(introduction);
        if (!focus)
        {
            auto* tools = new QHBoxLayout;
            search_ = new QLineEdit;
            search_->setObjectName(QStringLiteral("channelSearch"));
            search_->setPlaceholderText(QStringLiteral("搜索频道名称或 @channel_编号"));
            style_search_field(*search_);
            auto* search = button(QStringLiteral("搜索"), QStringLiteral("channelSearchButton"));
            auto* create = button(QStringLiteral("创建频道"), QStringLiteral("channelCreateButton"));
            tools->addWidget(search_, 1);
            tools->addWidget(search);
            tools->addWidget(create);
            layout->addLayout(tools);
            connect(search_, &QLineEdit::returnPressed, this, [this] { load(0); });
            connect(search, &QPushButton::clicked, this, [this] { load(0); });
            connect(create, &QPushButton::clicked, this, &channel_dialog::create);
        }
        list_ = new QListWidget;
        list_->setObjectName(QStringLiteral("channelList"));
        list_->setAlternatingRowColors(true);
        list_->setTextElideMode(Qt::ElideMiddle);
        layout->addWidget(list_, 1);
        status_ = new QLabel;
        status_->setObjectName(QStringLiteral("channelStatus"));
        status_->setTextFormat(Qt::PlainText);
        status_->setWordWrap(true);
        layout->addWidget(status_);
        auto* actions = new QHBoxLayout;
        more_ = button(QStringLiteral("加载更多"), QStringLiteral("channelMoreButton"));
        more_->hide();
        remove_ = button({}, QStringLiteral("channelLeaveButton"));
        enter_ = button({}, QStringLiteral("channelOpenButton"));
        enter_->setProperty("primary", true);
        actions->addWidget(more_);
        share_ = button(QStringLiteral("复制标识"), QStringLiteral("channelShareButton"));
        keys_ = button(QStringLiteral("发布 API"), QStringLiteral("channelKeysButton"));
        actions->addWidget(share_);
        actions->addWidget(keys_);
        connect(share_, &QPushButton::clicked, this, [this]
        {
            auto const id = entries_.at(list_->currentRow()).conversation;
            auto const handle = QStringLiteral("@channel_%1").arg(id);
            QGuiApplication::clipboard()->setText(handle);
            status_->setText(QStringLiteral("已复制 %1").arg(handle));
        });
        connect(keys_, &QPushButton::clicked, this, [this]
        {
            show_publish_dialog(this, client_, entries_.at(list_->currentRow()).conversation);
        });
        actions->addStretch();
        actions->addWidget(remove_);
        actions->addWidget(enter_);
        layout->addLayout(actions);
        connect(more_, &QPushButton::clicked, this, [this] { load(next_); });
        connect(enter_, &QPushButton::clicked, this, &channel_dialog::enter);
        connect(remove_, &QPushButton::clicked, this, &channel_dialog::remove);
        connect(list_,
                &QListWidget::currentRowChanged,
                this,
                [this]
                {
                    status_->clear();
                    update_controls();
                });
        connect(list_, &QListWidget::itemActivated, this, &channel_dialog::activate);
        connect(&client_, &client_bridge::channels_received, this, &channel_dialog::received);
        connect(&client_, &client_bridge::channel_action_finished, this, &channel_dialog::finished);
        connect(&client_, &client_bridge::disconnected, this, &QDialog::reject);
        resize(chat_theme::metrics().dialog.narrow_width + 100, focus ? 265 : list_dialog_height(host));
        if (focus)
        {
            append({focus->id, to_utf8(focus->username), focus->subscriber() ? 0 : user_, focus->member_count ? focus->member_count - 1 : 0, true});
            list_->setCurrentRow(0);
        }
        else
        {
            load(0);
        }
        update_controls();
    }

    std::optional<conversation_data> choose() { return exec() == QDialog::Accepted ? std::move(selected_) : std::nullopt; }

   private:
    QPushButton* button(QString const& text, QString const& name)
    {
        auto* result = new QPushButton(text, this);
        result->setObjectName(name);
        result->setAutoDefault(false);
        return result;
    }

    void load(qint64 before)
    {
        if (!before)
        {
            auto const query = search_->text().trimmed();
            if (query.toUtf8().size() > 256)
            {
                status_->setText(QStringLiteral("搜索词过长，请缩短后重试"));
                return;
            }
            query_ = query;
            list_->clear();
            entries_.clear();
            next_ = 0;
        }
        status_->setText(QStringLiteral("正在加载…"));
        request_ = client_.list_channels(query_, before);
        update_controls();
    }

    static QString identity(chat::channel_info const& channel)
    {
        auto const owner =
            channel.owner_username.empty() ? QStringLiteral("用户 %1").arg(channel.owner) : QStringLiteral("@") + from_utf8(channel.owner_username);
        return channel.owner ? QStringLiteral("@channel_%1  ·  %2").arg(QString::number(channel.conversation), owner)
                             : QStringLiteral("@channel_%1").arg(channel.conversation);
    }

    void append(chat::channel_info const& channel)
    {
        auto const role = channel.owner == user_ ? QStringLiteral("我的频道  ·  ") : channel.subscribed ? QStringLiteral("已订阅  ·  ") : QString{};
        auto const label = QStringLiteral("%1   %2\n%3%4 位订阅者")
                               .arg(from_utf8(channel.title), identity(channel), role, QString::number(channel.subscriber_count));
        entries_.append(channel);
        auto* row = new QListWidgetItem(label, list_);
        row->setToolTip(Qt::convertFromPlainText(label));
    }

    void activate()
    {
        if (!enter_->isEnabled())
        {
            return;
        }
        auto const& channel = entries_[list_->currentRow()];
        if (channel.subscribed)
        {
            enter();
            return;
        }
        status_->setText(
            QStringLiteral("「%1」 %2\n订阅后可查看全部历史消息，只有创建者可以发布。").arg(from_utf8(channel.title), identity(channel)));
        enter_->setFocus();
    }

    void received(quint64 request, chat::channels_result const& page, QString const& error)
    {
        if (request != request_)
        {
            return;
        }
        request_ = 0;
        if (error.isEmpty())
        {
            for (auto const& channel : page.channels)
            {
                append(channel);
            }
            next_ = page.next;
            status_->setText(entries_.isEmpty() ? QStringLiteral("未找到公开频道") : QString{});
            if (list_->currentRow() < 0 && !entries_.isEmpty())
            {
                list_->setCurrentRow(0);
            }
        }
        else
        {
            status_->setText(error);
        }
        update_controls();
    }

    void update_controls()
    {
        auto const index = list_->currentRow();
        auto const valid = index >= 0 && index < entries_.size();
        auto const subscribed = valid && entries_[index].subscribed;
        more_->setVisible(next_ > 0);
        more_->setEnabled(!request_);
        enter_->setText(subscribed ? QStringLiteral("打开频道") : QStringLiteral("订阅并打开"));
        enter_->setEnabled(valid && !request_);
        share_->setEnabled(valid && !request_);
        keys_->setVisible(valid && entries_[index].owner == user_);
        keys_->setEnabled(!request_);
        remove_->setVisible(subscribed && !search_);
        remove_->setEnabled(!request_);
        remove_->setText(valid && entries_[index].owner == user_ ? QStringLiteral("删除频道") : QStringLiteral("退订"));
    }

    void create()
    {
        bool accepted = false;
        auto const title = prompt_text(this, QStringLiteral("创建公开频道"), QStringLiteral("频道名称"), {}, accepted).trimmed();
        if (!accepted || !isVisible())
        {
            return;
        }
        if (!chat::valid_group_title(to_utf8(title)))
        {
            status_->setText(QStringLiteral("请输入有效的频道名称，最多 256 字节"));
            return;
        }
        selected_.emplace();
        selected_->kind = chat::conversation_kind::kChannel;
        selected_->username = title;
        selected_->member_count = 1;
        selected_->speech_role = chat::member_role::kOwner;
        request_ = client_.create_channel(title);
        setEnabled(false);
    }

    void enter()
    {
        if (!enter_->isEnabled())
        {
            return;
        }
        auto const& channel = entries_[list_->currentRow()];
        selected_.emplace();
        selected_->id = channel.conversation;
        selected_->username = from_utf8(channel.title);
        selected_->kind = chat::conversation_kind::kChannel;
        selected_->member_count = channel.subscriber_count + (channel.subscribed ? 1 : 2);
        selected_->speech_role = channel.owner == user_ ? chat::member_role::kOwner : chat::member_role::kMember;
        if (channel.subscribed)
        {
            accept();
            return;
        }
        request_ = client_.subscribe_channel(channel.conversation);
        setEnabled(false);
    }

    void remove()
    {
        auto const channel = entries_[list_->currentRow()];
        auto const owner = channel.owner == user_;
        auto const prompt = owner ? QStringLiteral("确定删除「%1」？所有订阅者都将失去访问权限，频道消息无法恢复。")
                                  : QStringLiteral("确定退订「%1」？退订后将不再接收消息。");
        if (!confirm_action(
                this, remove_->text(), prompt.arg(from_utf8(channel.title) + QStringLiteral(" #%1").arg(channel.conversation)), remove_->text()) ||
            !isVisible())
        {
            return;
        }
        selected_.reset();
        request_ = owner ? client_.delete_channel(channel.conversation) : client_.unsubscribe_channel(channel.conversation);
        setEnabled(false);
    }

    void finished(quint64 request, qint64 opened, QString const& error)
    {
        if (request != request_)
        {
            return;
        }
        request_ = 0;
        if (!error.isEmpty())
        {
            selected_.reset();
            status_->setText(error);
            setEnabled(true);
            update_controls();
            return;
        }
        if (selected_)
        {
            selected_->id = opened;
        }
        accept();
    }

    std::optional<conversation_data> selected_;
    client_bridge& client_;
    qint64 user_;
    quint64 request_ = 0;
    qint64 next_ = 0;
    QString query_;
    QList<chat::channel_info> entries_;
    QLineEdit* search_ = nullptr;
    QListWidget* list_;
    QLabel* status_;
    QPushButton* share_;
    QPushButton* keys_;
    QPushButton* more_;
    QPushButton* enter_;
    QPushButton* remove_;
};
}

void chat_widget::show_channels(qint64 id)
{
    if (!client_ || !connection_available_)
    {
        show_error(QStringLiteral("连接后可管理频道"));
        return;
    }
    channel_dialog dialog(*this, *client_, conversation(id));
    if (auto selected = dialog.choose())
    {
        open_conversation(std::move(*selected));
        client_->sync_conversations();
    }
}
