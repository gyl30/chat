#include "forward_dialog.hpp"
#include "avatar.hpp"
#include "conversation_model.hpp"
#include "message_selection_bar.hpp"
#include "empty_state.hpp"
#include "message_model.hpp"
#include "theme.hpp"
#include "contacts_panel.hpp"
#include "user_model.hpp"
#include "user_delegate.hpp"
#include <QButtonGroup>
#include <QDialogButtonBox>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QScrollBar>
#include <QShortcut>
#include <QSignalBlocker>
#include <QSet>
#include <algorithm>
#include <QVBoxLayout>

forward_dialog::forward_dialog(sources const& sources, QList<QPersistentModelIndex> rows, QWidget* parent)
    : QDialog(parent), sources_(sources), rows_(std::move(rows))
{
    setWindowTitle(QStringLiteral("选择转发目标"));
    build_form();
    frame_dialog(*this);
    resize(428, 480);
    connect_sources();
    populate();
    search_->setFocus();
}

void forward_dialog::build_form()
{
    auto* layout = new QVBoxLayout(this);
    search_ = new QLineEdit;
    search_->setObjectName(QStringLiteral("forwardSearch"));
    style_search_field(*search_);
    search_->setPlaceholderText(QStringLiteral("搜索好友或群聊"));
    layout->addWidget(search_);
    targets_ = new QListWidget;
    targets_->setObjectName(QStringLiteral("forwardTargets"));
    targets_->setItemDelegate(new user_delegate(targets_));
    targets_->setMouseTracking(true);
    targets_->setUniformItemSizes(true);
    targets_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    layout->addWidget(targets_, 1);
    empty_ = new empty_state(*targets_->viewport());
    preview_ = new QLabel;
    preview_->setObjectName(QStringLiteral("forwardPreview"));
    preview_->setTextFormat(Qt::PlainText);
    preview_->setWordWrap(true);
    layout->addWidget(preview_);
    if (rows_.size() >= 2 && rows_.size() <= 50)
    {
        add_mode_buttons(this);
        layout->addWidget(modes_bar_);
    }
    auto* buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel);
    send_ = buttons->button(QDialogButtonBox::Ok);
    send_->setText(QStringLiteral("确认转发"));
    send_->setProperty("primary", true);
    buttons->button(QDialogButtonBox::Cancel)->setText(QStringLiteral("取消"));
    layout->addWidget(buttons);
    connect(buttons, &QDialogButtonBox::accepted, this, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
}

void forward_dialog::add_mode_buttons(QWidget* form)
{
    modes_bar_ = new QWidget(form);
    auto* modes = new QHBoxLayout(modes_bar_);
    modes->setContentsMargins(0, 0, 0, 0);
    modes->setSpacing(0);
    auto* options = new QButtonGroup(this);
    auto* individual = new QPushButton(QStringLiteral("逐条转发"));
    bundle_ = new QPushButton(QStringLiteral("合并转发"));
    bundle_->setObjectName(QStringLiteral("bundleMode"));
    for (auto* choice : {individual, bundle_})
    {
        choice->setAutoDefault(false);
        choice->setCheckable(true);
        choice->setProperty("forwardMode", true);
        options->addButton(choice);
        modes->addWidget(choice);
    }
    individual->setChecked(true);
    connect(bundle_, &QPushButton::toggled, this, &forward_dialog::refresh);
}

void forward_dialog::connect_sources()
{
    connect(targets_, &QListWidget::currentRowChanged, this, &forward_dialog::refresh);
    connect(search_, &QLineEdit::textChanged, this, &forward_dialog::populate);
    auto* choose_first = new QShortcut(search_);
    choose_first->setKeys({QKeySequence(Qt::Key_Return), QKeySequence(Qt::Key_Enter)});
    choose_first->setContext(Qt::WidgetShortcut);
    connect(choose_first,
            &QShortcut::activated,
            this,
            [this]
            {
                if (targets_->count() > 0)
                {
                    targets_->setCurrentRow(0);
                    targets_->setFocus();
                }
            });
    connect(&sources_.conversations, &QAbstractItemModel::modelReset, this, &forward_dialog::populate);
    connect(&sources_.contacts.model(), &QAbstractItemModel::modelReset, this, &forward_dialog::populate);
    connect(&sources_.avatars, &avatar_cache::changed, this, &forward_dialog::populate);
    connect(&sources_.messages, &QAbstractItemModel::dataChanged, this, &forward_dialog::refresh);
    connect(&sources_.messages, &QAbstractItemModel::rowsRemoved, this, &forward_dialog::refresh);
    connect(&sources_.messages, &QAbstractItemModel::modelReset, this, &forward_dialog::refresh);
    connect(&sources_.contacts, &contacts_panel::changed, this, &forward_dialog::refresh);
}

bool forward_dialog::merged() const { return bundle_ && bundle_->isChecked(); }

QList<qint64> forward_dialog::source_ids() const
{
    QList<qint64> ids;
    for (auto const& index : rows_)
    {
        if (index.isValid() && index.flags().testFlag(Qt::ItemIsSelectable) &&
            index.data(message_model::kContentRole).toString() == QStringLiteral("message"))
        {
            ids.append(index.data(message_model::kIdRole).toLongLong());
        }
    }
    return ids;
}

void forward_dialog::refresh()
{
    auto const ids = source_ids();
    auto* target = targets_->currentItem();
    empty_->set_message(targets_->count()                     ? QString{}
                        : search_->text().trimmed().isEmpty() ? QStringLiteral("暂无可转发的会话")
                                                              : QStringLiteral("未找到转发目标"),
                        u"search");
    send_->setVisible(targets_->count() != 0);
    if (modes_bar_)
    {
        modes_bar_->setVisible(targets_->count() != 0);
    }
    bool const complete = !ids.isEmpty() && (!merged() || ids.size() == rows_.size());
    send_->setEnabled(sources_.available() && target && complete);
    if (!target)
    {
        preview_->hide();
        return;
    }
    QString excerpt;
    if (!ids.isEmpty())
    {
        excerpt = sources_.messages.message_index(ids.front()).data(message_model::kTextRole).toString().simplified();
        excerpt = preview_->fontMetrics().elidedText(excerpt, Qt::ElideRight, std::max(180, targets_->viewport()->width() - 12));
    }
    preview_->setText(complete ? QStringLiteral("转发给 %1 · %2 条消息\n%3").arg(target->text()).arg(ids.size()).arg(excerpt)
                               : QStringLiteral("所选消息已不可转发"));
    preview_->show();
}

void forward_dialog::add_target(qint64 id,
                                qint64 peer,
                                QString const& name,
                                QString const& username,
                                QString const& nickname,
                                qint64 avatar,
                                QString const& query,
                                qint64 previous,
                                qint64 previous_peer)
{
    if (!name.contains(query, Qt::CaseInsensitive) && !username.contains(query, Qt::CaseInsensitive) &&
        !nickname.contains(query, Qt::CaseInsensitive))
    {
        return;
    }
    auto* item = new QListWidgetItem(name, targets_);
    item->setData(Qt::DecorationRole, sources_.avatars.image(avatar));
    if (auto const presence = sources_.presence(peer))
    {
        item->setData(user_model::kOnlineRole, presence->online);
        item->setData(user_model::kLastSeenRole, presence->last_seen);
    }
    item->setToolTip(username);
    item->setData(Qt::UserRole, id);
    item->setData(Qt::UserRole + 1, peer);
    if ((previous && id == previous) || (previous_peer && previous_peer == peer))
    {
        targets_->setCurrentItem(item);
    }
}

void forward_dialog::populate()
{
    auto const* selected = targets_->currentItem();
    qint64 const previous = selected ? selected->data(Qt::UserRole).toLongLong() : 0;
    qint64 const previous_peer = selected ? selected->data(Qt::UserRole + 1).toLongLong() : 0;
    QSignalBlocker block(targets_);
    auto const scroll = targets_->verticalScrollBar()->value();
    targets_->clear();
    auto const query = search_->text().trimmed();
    QSet<qint64> peers;
    for (auto const& room : sources_.conversations.items())
    {
        if (!room.group)
        {
            peers.insert(room.user);
        }
        if (!room.speech_blocked())
        {
            add_target(room.id,
                       room.group ? 0 : room.user,
                       room.display_name(),
                       room.username,
                       room.nickname,
                       room.avatar_key(),
                       query,
                       previous,
                       previous_peer);
        }
    }
    auto const& contacts = sources_.contacts.model();
    for (int i = 0; i < contacts.rowCount(); ++i)
    {
        auto* user = contacts.user_at(contacts.index(i));
        if (!peers.contains(user->id))
        {
            add_target(0, user->id, user->display_name(), user->username, user->nickname, user->id, query, previous, previous_peer);
        }
    }
    targets_->verticalScrollBar()->setValue(scroll);
    refresh();
}

std::optional<forward_choice> forward_dialog::choice() const
{
    auto* target = targets_->currentItem();
    forward_choice result;
    result.messages = source_ids();
    result.merged = merged();
    if (!target || result.messages.isEmpty() || (result.merged && result.messages.size() != rows_.size()))
    {
        return std::nullopt;
    }
    result.conversation = target->data(Qt::UserRole).toLongLong();
    result.peer = target->data(Qt::UserRole + 1).toLongLong();
    return result;
}
