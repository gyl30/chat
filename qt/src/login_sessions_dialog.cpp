#include "login_sessions_dialog.hpp"
#include <chat/text.hpp>

#include <QDateTime>
#include <QHash>
#include <algorithm>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QListWidget>
#include <QStyledItemDelegate>
#include <QPainter>
#include <QMenu>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QDialogButtonBox>
#include <QVBoxLayout>

#include "account_deletion_dialog.hpp"
#include "popup_layer.hpp"
#include "client_bridge.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "icons.hpp"

namespace
{
struct session_platform
{
    QString title;
    char16_t const* icon;
};

session_platform platform_of(QString const& client_type)
{
    auto const words = client_type.toLower().split(QLatin1Char(' '), Qt::SkipEmptyParts);
    if (words == QStringList{QStringLiteral("ios")})
    {
        return {QStringLiteral("iOS"), u"phone"};
    }
    if (!words.isEmpty() && words.back() == QStringLiteral("desktop"))
    {
        static QHash<QString, QString> const systems{
            {QStringLiteral("linux"), QStringLiteral("Linux")},
            {QStringLiteral("winnt"), QStringLiteral("Windows")},
            {QStringLiteral("darwin"), QStringLiteral("macOS")},
            {QStringLiteral("freebsd"), QStringLiteral("FreeBSD")},
        };
        auto const system = words.size() > 1 ? systems.value(words.front()) : QString{};
        return {system.isEmpty() ? QStringLiteral("桌面端") : system + QStringLiteral(" 桌面端"), u"monitor"};
    }
    return {client_type.isEmpty() ? QStringLiteral("未知客户端") : client_type, u"monitor"};
}

enum device_role
{
    kIdRole = Qt::UserRole,
    kCurrentRole,
    kClientRole,
    kCreatedRole,
    kActiveRole,
    kPlaceholderRole,
};

class device_delegate final : public QStyledItemDelegate
{
   public:
    using QStyledItemDelegate::QStyledItemDelegate;

    QSize sizeHint(QStyleOptionViewItem const&, QModelIndex const& index) const override
    {
        return {0,
                index.data(kIdRole).isValid()           ? 58
                : index.data(kPlaceholderRole).toBool() ? chat_theme::metrics().list.sessions_placeholder_height
                                                        : 34};
    }

    void paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const override
    {
        if (index.data(kPlaceholderRole).toBool())
        {
            painter->save();
            auto const icon = QRect(option.rect.center().x() - 16, option.rect.center().y() - 30, 32, 32);
            svg_icon(u"monitor", themed("text_muted"), icon.size()).paint(painter, icon);
            auto const font = chat_font(option.font, chat_theme::metrics().font.body);
            painter->setFont(font);
            painter->setPen(themed("text_secondary"));
            painter->drawText(QRect(option.rect.left(), icon.bottom() + 10, option.rect.width(), 22), Qt::AlignCenter, index.data().toString());
            painter->restore();
            return;
        }
        if (!index.data(kIdRole).isValid())
        {
            painter->save();
            painter->setPen(themed("text_secondary"));
            painter->drawText(option.rect.adjusted(10, 0, -10, 0), Qt::AlignVCenter, index.data().toString());
            painter->restore();
            return;
        }
        if (option.state & (QStyle::State_Selected | QStyle::State_MouseOver))
        {
            painter->fillRect(option.rect, themed(option.state & QStyle::State_Selected ? "selected" : "canvas_hover"));
        }
        auto const platform = platform_of(index.data(kClientRole).toString());
        const auto details = platform.title + QStringLiteral(" · 最近活动 ") + index.data(kActiveRole).toString();
        painter->save();
        auto const icon = QRect(option.rect.left() + 12, option.rect.center().y() - 12, 24, 24);
        svg_icon(platform.icon, themed("accent"), icon.size()).paint(painter, icon);
        auto const left = icon.right() + 12;
        auto const width = option.rect.right() - left - 8;
        auto font = chat_font(option.font, chat_theme::metrics().font.title, true);
        painter->setFont(font);
        painter->setPen(themed("text"));
        painter->drawText(QRect(left, option.rect.top() + 7, width, 24),
                          Qt::AlignVCenter,
                          QFontMetrics(font).elidedText(index.data().toString(), Qt::ElideRight, width));
        font = chat_font(font, chat_theme::metrics().font.meta);
        painter->setFont(font);
        painter->setPen(themed("text_secondary"));
        painter->drawText(
            QRect(left, option.rect.top() + 31, width, 19), Qt::AlignVCenter, QFontMetrics(font).elidedText(details, Qt::ElideRight, width));
        painter->restore();
    }
};
}

login_sessions_dialog::login_sessions_dialog(client_bridge& client, QWidget* parent) : QDialog(parent), client_(client)
{
    setObjectName(QStringLiteral("loginSessionsDialog"));
    setWindowTitle(QStringLiteral("账号安全与登录设备"));
    resize(chat_theme::metrics().dialog.medium_width, 470);
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this);
    build_device_list(*layout);
    build_password_dialog();
    status_ = new QLabel(this);
    status_->setObjectName(QStringLiteral("loginSessionsStatus"));
    status_->setTextFormat(Qt::PlainText);
    status_->setWordWrap(true);
    layout->addWidget(status_);
    status_->hide();
    connect_session_events();
    update_actions();
    refresh();
}

QPushButton* login_sessions_dialog::make_button(QString title, QString name)
{
    auto* result = new QPushButton(std::move(title), this);
    result->setObjectName(std::move(name));
    result->setAutoDefault(false);
    return result;
}

void login_sessions_dialog::build_device_list(QVBoxLayout& layout)
{
    sessions_ = new QListWidget(this);
    sessions_->setObjectName(QStringLiteral("loginSessionsList"));
    sessions_->setItemDelegate(new device_delegate(sessions_));
    sessions_->setMouseTracking(true);
    sessions_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    sessions_->setContextMenuPolicy(Qt::CustomContextMenu);
    layout.addWidget(sessions_, 1);

    auto* actions = new QHBoxLayout;
    password_entry_ = make_button(QStringLiteral("修改密码"), QStringLiteral("openLoginPassword"));
    revoke_others_ = make_button(QStringLiteral("退出其他所有设备"), QStringLiteral("revokeOtherLoginSessions"));
    auto* reload = make_button(QStringLiteral("刷新"), QStringLiteral("refreshLoginSessions"));
    delete_account_ = make_button(QStringLiteral("注销账号"), QStringLiteral("openAccountDeletion"));
    delete_account_->setProperty("dangerAction", true);
    actions->addWidget(password_entry_);
    actions->addWidget(revoke_others_);
    actions->addStretch();
    actions->addWidget(reload);
    actions->addWidget(delete_account_);
    layout.addLayout(actions);

    connect(delete_account_,
            &QPushButton::clicked,
            this,
            [this]
            {
                auto* deletion = new account_deletion_dialog(client_, this);
                deletion->setAttribute(Qt::WA_DeleteOnClose);
                deletion->open();
            });

    connect(reload, &QPushButton::clicked, this, [this] { refresh(); });
    connect(sessions_, &QListWidget::itemActivated, this, [this](QListWidgetItem* item) { revoke(*item); });
    connect(sessions_, &QListWidget::customContextMenuRequested, this, &login_sessions_dialog::show_device_menu);
    connect(revoke_others_, &QPushButton::clicked, this, &login_sessions_dialog::revoke_others);
}

void login_sessions_dialog::build_password_dialog()
{
    password_dialog_ = new QDialog(this);
    password_dialog_->setWindowTitle(QStringLiteral("修改密码"));
    auto* layout = new QVBoxLayout(password_dialog_);
    frame_dialog(*password_dialog_, false);
    auto* hint = new QLabel(QStringLiteral("修改密码后，其他登录会话会退出，当前会话保持登录。"), password_dialog_);
    hint->setWordWrap(true);
    layout->addWidget(hint);
    auto* form = new QFormLayout;
    auto password_field = [&](QString label, QString name)
    {
        auto* field = new QLineEdit(password_dialog_);
        field->setObjectName(std::move(name));
        field->setEchoMode(QLineEdit::Password);
        form->addRow(std::move(label), field);
        connect(field, &QLineEdit::textChanged, this, [this] { update_actions(); });
        return field;
    };
    current_password_ = password_field(QStringLiteral("当前密码"), QStringLiteral("currentLoginPassword"));
    new_password_ = password_field(QStringLiteral("新密码"), QStringLiteral("newLoginPassword"));
    repeat_password_ = password_field(QStringLiteral("确认新密码"), QStringLiteral("repeatLoginPassword"));
    layout->addLayout(form);
    password_status_ = new QLabel(password_dialog_);
    password_status_->setWordWrap(true);
    password_status_->setTextFormat(Qt::PlainText);
    password_status_->hide();
    layout->addWidget(password_status_);
    auto* buttons = new QDialogButtonBox(QDialogButtonBox::Cancel, password_dialog_);
    change_password_ = buttons->addButton(QStringLiteral("修改密码"), QDialogButtonBox::AcceptRole);
    change_password_->setObjectName(QStringLiteral("changeLoginPassword"));
    change_password_->setAutoDefault(false);
    layout->addWidget(buttons);

    connect(buttons, &QDialogButtonBox::rejected, password_dialog_, &QDialog::reject);
    connect(password_dialog_,
            &QDialog::finished,
            this,
            [this]
            {
                for (auto* field : {current_password_, new_password_, repeat_password_})
                {
                    field->clear();
                }
                password_status_->hide();
            });
    connect(password_entry_,
            &QPushButton::clicked,
            this,
            [this]
            {
                current_password_->setFocus(Qt::ShortcutFocusReason);
                password_dialog_->open();
            });
    connect(change_password_, &QPushButton::clicked, this, &login_sessions_dialog::submit_password);
}

void login_sessions_dialog::connect_session_events()
{
    auto close_on_session_loss = [this]
    {
        for (auto* confirmation : owned_dialogs(*this))
        {
            if (confirmation->objectName() == QStringLiteral("confirmationDialog"))
            {
                confirmation->reject();
            }
        }
        password_dialog_->reject();
        reject();
    };
    connect(&client_, &client_bridge::disconnected, this, close_on_session_loss);
    connect(&client_, &client_bridge::login_revoked, this, close_on_session_loss);
    connect(&client_, &client_bridge::login_sessions_changed, this, [this] { refresh(); });
    connect(&client_, &client_bridge::login_sessions_received, this, &login_sessions_dialog::show_sessions);
    connect(&client_, &client_bridge::login_management_finished, this, &login_sessions_dialog::finish_management);
}

void login_sessions_dialog::show_device_menu(QPoint position)
{
    auto const* item = sessions_->itemAt(position);
    if (!item || !item->data(kIdRole).isValid() || item->data(kCurrentRole).toBool() || pending_)
    {
        return;
    }
    auto const id = item->data(kIdRole);
    QMenu menu(this);
    connect(this, &QDialog::finished, &menu, &QMenu::close);
    if (auto* exit = menu.addAction(QStringLiteral("退出设备")); menu.exec(sessions_->viewport()->mapToGlobal(position)) == exit)
    {
        for (int i = 0; i < sessions_->count(); ++i)
        {
            if (sessions_->item(i)->data(kIdRole) == id)
            {
                revoke(*sessions_->item(i));
                break;
            }
        }
    }
}

void login_sessions_dialog::show_sessions(quint64 request, std::vector<chat::login_session> sessions, QString const& error)
{
    if (request != request_)
    {
        return;
    }
    if (!error.isEmpty())
    {
        status_->setText(error);
        status_->show();
        return;
    }
    auto const* selected = sessions_->currentItem();
    auto const selected_id = selected ? selected->data(kIdRole).toLongLong() : 0;
    sessions_->clear();
    auto local_time = [](qint64 milliseconds)
    { return QDateTime::fromMSecsSinceEpoch(milliseconds).toString(QStringLiteral("yyyy-MM-dd HH:mm:ss")); };
    for (const bool current : {true, false})
    {
        bool heading_added = false;
        for (auto const& session : sessions)
        {
            if (session.current != current)
            {
                continue;
            }
            if (!heading_added)
            {
                auto* heading = new QListWidgetItem(current ? QStringLiteral("当前设备") : QStringLiteral("其他设备"), sessions_);
                heading->setFlags(Qt::NoItemFlags);
                heading_added = true;
            }
            auto* row = new QListWidgetItem(QString::fromStdString(session.device_name), sessions_);
            row->setData(kIdRole, static_cast<qint64>(session.id));
            row->setData(kCurrentRole, current);
            row->setData(kClientRole, QString::fromStdString(session.client_type));
            row->setData(kCreatedRole, local_time(session.created_at));
            row->setData(kActiveRole, local_time(session.last_seen));
            if (session.id == selected_id)
            {
                sessions_->setCurrentItem(row);
            }
        }
    }
    if (std::ranges::none_of(sessions, [](auto const& session) { return !session.current; }))
    {
        auto* heading = new QListWidgetItem(QStringLiteral("其他设备"), sessions_);
        heading->setFlags(Qt::NoItemFlags);
        auto* hint = new QListWidgetItem(QStringLiteral("没有其他已登录的设备"), sessions_);
        hint->setFlags(Qt::NoItemFlags);
        hint->setData(kPlaceholderRole, true);
    }
    update_actions();
}

void login_sessions_dialog::finish_management(QString const& message, bool success)
{
    pending_ = false;
    if (password_dialog_->isVisible())
    {
        if (success)
        {
            password_dialog_->accept();
        }
        else
        {
            password_status_->setText(message);
            password_status_->setVisible(!message.isEmpty());
        }
    }
    status_->setText(message);
    status_->setVisible(!message.isEmpty());
    update_actions();
    if (success)
    {
        refresh();
    }
}

void login_sessions_dialog::revoke_others()
{
    if (confirm_action(this, QStringLiteral("退出其他设备"), QStringLiteral("退出所有其他会话，保留当前会话？"), QStringLiteral("退出其他设备")))
    {
        begin_action();
        client_.revoke_other_login_sessions();
    }
}

void login_sessions_dialog::submit_password()
{
    if (new_password_->text() != repeat_password_->text() || !chat::valid_password(new_password_->text().toStdString()))
    {
        password_status_->setText(QStringLiteral("两次输入的新密码须一致，且不超过 %1 个 UTF-8 字节。").arg(chat::kMaxPasswordBytes));
        password_status_->show();
        return;
    }
    auto const current = current_password_->text();
    auto const replacement = new_password_->text();
    current_password_->clear();
    new_password_->clear();
    repeat_password_->clear();
    begin_action();
    client_.change_password(current, replacement);
}

void login_sessions_dialog::refresh() { request_ = client_.get_login_sessions(); }

void login_sessions_dialog::revoke(QListWidgetItem const& item)
{
    auto const id = item.data(kIdRole).toLongLong();
    if (!id || item.data(kCurrentRole).toBool() || pending_)
    {
        return;
    }
    if (confirm_action(this, QStringLiteral("退出设备"), QStringLiteral("退出「%1」的登录会话？").arg(item.text()), QStringLiteral("退出设备")))
    {
        begin_action();
        client_.revoke_login_session(id);
    }
}

void login_sessions_dialog::begin_action()
{
    pending_ = true;
    update_actions();
}

void login_sessions_dialog::update_actions()
{
    bool has_other = false;
    for (int i = 0; i < sessions_->count(); ++i)
    {
        auto const* item = sessions_->item(i);
        has_other |= item->data(kIdRole).isValid() && !item->data(kCurrentRole).toBool();
    }
    revoke_others_->setVisible(has_other);
    revoke_others_->setEnabled(!pending_ && has_other);
    password_entry_->setEnabled(!pending_);
    delete_account_->setEnabled(!pending_);
    change_password_->setEnabled(!pending_ && !current_password_->text().isEmpty() && !new_password_->text().isEmpty() &&
                                 !repeat_password_->text().isEmpty());
}
