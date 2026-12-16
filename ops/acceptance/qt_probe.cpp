#include <QDateEdit>
#include <QStackedWidget>
#include "message_delegate.hpp"
#include <iostream>
#include <QListWidget>
#include <QScrollArea>
#include <QScrollBar>
#include <QScreen>
#include <QStyleHints>
#include <QStyleOptionSlider>
#include <QTextBlock>
#include <QTextLayout>
#include <QApplication>
#include <QTextBrowser>
#include <QClipboard>
#include <QCheckBox>
#include <QRadioButton>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QDialogButtonBox>
#include <QInputDialog>
#include <QLabel>
#include <QAbstractButton>
#include <QFileDialog>
#include <QFileInfo>
#include <QHash>
#include <QComboBox>
#include <QCryptographicHash>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLineEdit>
#include <QListView>
#include <QMenu>
#include <QPlainTextEdit>
#include <QSocketNotifier>
#include <QTimer>
#include <QToolButton>
#include <QTabBar>
#include <QTabWidget>
#include <QTreeWidget>
#include <QMessageBox>
#include <QPushButton>
#include "main_window.hpp"
#include "login_page.hpp"
#include "reconnect_controller.hpp"
#include "chat_widget.hpp"
#include "contacts_panel.hpp"
#include "request_banner.hpp"
#include "list_dialog.hpp"
#include "navigation_drawer.hpp"
#include "request_row.hpp"
#include "groups_panel.hpp"
#include "message_composer.hpp"
#include "message_selection_bar.hpp"
#include "reading_navigator.hpp"
#include "conversation_list.hpp"
#include "outgoing_queue.hpp"
#include "friend_list_model.hpp"
#include "client_bridge.hpp"
#include "download_tasks.hpp"
#include <optional>
#include <tuple>
#include <utility>
#include "conversation_model.hpp"
#include "conversation_delegate.hpp"
#include "message_preview.hpp"
#include "message_model.hpp"
#include "user_model.hpp"
#include "theme_manager.hpp"
#include "theme.hpp"
#include "settings_dialog.hpp"
#include "group_dialog.hpp"

namespace
{
void choose_menu_action(QWidget* view, QPoint point, QString const& label, QString const& child = {})
{
    QTimer::singleShot(0,
                       view,
                       [label, child]
                       {
                           auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget());
                           if (!menu)
                           {
                               return;
                           }
                           for (auto* action : menu->actions())
                           {
                               if (action->text() == label)
                               {
                                   if (!child.isEmpty() && action->menu())
                                   {
                                       for (auto* item : action->menu()->actions())
                                       {
                                           if (item->text() == child && item->isEnabled())
                                           {
                                               item->trigger();
                                               break;
                                           }
                                       }
                                       menu->close();
                                       return;
                                   }
                                   menu->setActiveAction(action);
                                   QKeyEvent key(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
                                   QApplication::sendEvent(menu, &key);
                                   return;
                               }
                           }
                           menu->close();
                       });
    emit view->customContextMenuRequested(point);
}

template <class... TArgs>
struct completion_barrier
{
    bool held = false;
    std::optional<std::tuple<TArgs...>> completion;

    template <class TDeliver>
    void receive(TDeliver deliver, TArgs... args)
    {
        if (held)
        {
            Q_ASSERT(!completion);
            completion.emplace(std::move(args)...);
        }
        else
        {
            deliver(std::move(args)...);
        }
    }

    template <class TDeliver>
    void release(TDeliver deliver)
    {
        held = false;
        if (auto done = std::exchange(completion, std::nullopt))
        {
            std::apply(deliver, std::move(*done));
        }
    }
};

struct probe_controls
{
    QJsonObject deliveries;
    QHash<QString, QJsonObject> attachment_receipts;
    bool trace_receipts = false;
    QJsonArray receipt_changes;
    completion_barrier<qint64, QString> text_save;
    completion_barrier<qint64, quint64, QString> download;
};

QJsonArray profile_media_rows(QWidget const& dialog)
{
    QJsonArray rows;
    for (auto const* name : {"profileMediaImages", "profileMediaFiles", "profileMediaLinks"})
    {
        auto const* entry = dialog.findChild<QPushButton*>(name);
        if (entry && entry->isVisible())
        {
            rows.append(entry->text());
        }
    }
    return rows;
}

QJsonObject dispatch(main_window& window, probe_controls& controls, QJsonObject const& cmd)
{
    auto* edit = window.findChild<QPlainTextEdit*>("messageEdit");
    auto* conv = window.findChild<QListView*>("conversationList");
    auto* view = window.findChild<QListView*>("messageList");
    auto* chat = window.findChild<chat_widget*>();
    auto* model = view->model();
    auto button = [&window](const char* name) { return window.findChild<QAbstractButton*>(name); };
    auto op = cmd["op"].toString();
    QJsonObject out;
    if (op == "deliveries")
    {
        return controls.deliveries;
    }
    else if (op == "login")
    {
        if (cmd.contains("server"))
        {
            window.findChild<QLineEdit*>("serverUrlEdit")->setText(cmd["server"].toString());
        }
        window.findChild<QLineEdit*>("loginUsernameEdit")->setText(cmd["user"].toString());
        window.findChild<QLineEdit*>("loginPasswordEdit")->setText(cmd["password"].toString(QStringLiteral("pass")));
        button("loginButton")->click();
    }
    else if (op == "devices")
    {
        if (cmd["open"].toBool())
        {
            window.show_settings();
            auto* open = button("settingsDevicesButton");
            QTimer::singleShot(0, open, &QAbstractButton::click);
        }
        auto* dialog = window.findChild<QDialog*>("loginSessionsDialog");
        if (dialog && dialog->isVisible())
        {
            auto* list = dialog->findChild<QListWidget*>("loginSessionsList");
            QJsonArray rows;
            for (int i = 0; i < list->count(); ++i)
            {
                auto* row = list->item(i);
                auto const id = row->data(Qt::UserRole).toLongLong();
                if (!id)
                {
                    continue;
                }
                rows << QJsonObject{{"id", id},
                                    {"name", row->text()},
                                    {"type", row->data(Qt::UserRole + 2).toString()},
                                    {"created", row->data(Qt::UserRole + 3).toString()},
                                    {"seen", row->data(Qt::UserRole + 4).toString()},
                                    {"current", row->data(Qt::UserRole + 1).toBool()}};
                if (cmd["select"].toInteger() == id)
                {
                    list->setCurrentItem(row);
                }
            }
            out["rows"] = rows;
            out["status"] = dialog->findChild<QLabel*>("loginSessionsStatus")->text();
            auto const* selected = list->currentItem();
            out["revoke_enabled"] = selected && selected->data(Qt::UserRole).isValid() && !selected->data(Qt::UserRole + 1).toBool();
            out["other_enabled"] = button("revokeOtherLoginSessions")->isEnabled();
            if (cmd["revoke"].toBool())
            {
                QTimer::singleShot(0,
                                   list,
                                   [list]
                                   {
                                       if (auto* item = list->currentItem())
                                       {
                                           list->scrollToItem(item);
                                           choose_menu_action(list, list->visualItemRect(item).center(), QStringLiteral("退出设备"));
                                       }
                                   });
            }
            if (cmd["others"].toBool())
            {
                auto* revoke = button("revokeOtherLoginSessions");
                QTimer::singleShot(0, revoke, &QAbstractButton::click);
            }
            if (cmd.contains("new"))
            {
                button("openLoginPassword")->click();
                dialog->findChild<QLineEdit*>("currentLoginPassword")->setText(cmd["password"].toString());
                dialog->findChild<QLineEdit*>("newLoginPassword")->setText(cmd["new"].toString());
                dialog->findChild<QLineEdit*>("repeatLoginPassword")->setText(cmd["new"].toString());
                button("changeLoginPassword")->click();
            }
            if (cmd["close"].toBool())
            {
                dialog->reject();
                window.settings_->reject();
            }
        }
    }
    else if (op == "login_state")
    {
        out["user"] = chat->self_user();
        out["status"] = window.login_page_->status_->text();
        out["reconnecting"] = window.reconnect_->active();
        out["reconnectTimers"] = window.reconnect_->scheduled();
        auto* connection = window.findChild<QAbstractButton*>("connectionStatusButton");
        out["connectionText"] = connection->isVisible() ? connection->text() : QString{};
        out["password_empty"] = window.login_page_->password_edit_->text().isEmpty();
        out["connected"] = window.connected_;
        out["server_editable"] = window.login_page_->server_edit_->isEnabled();
    }
    else if (op == "draft_debounce")
    {
        if (cmd["hold"].toBool())
        {
            chat->composer_->draft_timer_->setInterval(60000);
        }
        out["pending"] = chat->composer_->draft_timer_->isActive();
    }
    else if (op == "select")
    {
        auto* cm = static_cast<conversation_model*>(conv->model());
        auto idx = cm->index_for_conversation(cmd["conv"].toInteger());
        out["ok"] = idx.isValid();
        if (idx.isValid())
        {
            conv->setCurrentIndex(idx);
            QMetaObject::invokeMethod(conv->itemDelegate(), "body_clicked", Q_ARG(QModelIndex, idx));
        }
    }
    else if (op == "send")
    {
        if (cmd.contains("text"))
        {
            edit->setPlainText(cmd["text"].toString());
        }
        out["enabled"] = button("sendButton")->isEnabled();
        button("sendButton")->click();
    }
    else if (op == "contacts")
    {
        if (cmd["open"].toBool())
        {
            chat->contacts_->show();
        }
        if (cmd.contains("filter"))
        {
            chat->contacts_->search_->setText(cmd["filter"].toString());
        }
        auto* friends = chat->contacts_->friends_;
        if (cmd["remarkRace"].toBool())
        {
            for (int row = 0; row < friends->rowCount(); ++row)
            {
                auto const index = friends->index(row);
                if (!friends->source_index(index).isValid())
                {
                    continue;
                }
                auto* view = chat->contacts_->view_;
                int emitted = 0;
                auto const signal = QObject::connect(chat->contacts_, &contacts_panel::remark_requested, view, [&] { ++emitted; });
                QTimer watch;
                QObject::connect(&watch,
                                 &QTimer::timeout,
                                 view,
                                 [&]
                                 {
                                     if (auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget()))
                                     {
                                         menu->setActiveAction(menu->actions().front());
                                         QKeyEvent enter(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
                                         QApplication::sendEvent(menu, &enter);
                                     }
                                     else if (auto* editor = qobject_cast<QInputDialog*>(QApplication::activeModalWidget()))
                                     {
                                         watch.stop();
                                         out["remarkOpened"] = true;
                                         chat->contacts_->set_contacts({});
                                         editor->setTextValue(QStringLiteral("已失效的备注"));
                                         editor->accept();
                                     }
                                 });
                view->scrollTo(index);
                watch.start(10);
                emit view->customContextMenuRequested(view->visualRect(index).center());
                QObject::disconnect(signal);
                out["remarkWrites"] = emitted;
                break;
            }
        }
        if (cmd.contains("toggle"))
        {
            for (int row = 0; row < friends->rowCount(); ++row)
            {
                auto ix = friends->index(row, 0);
                if (ix.data(friend_list_model::kHeaderRole).toBool() && ix.data() == cmd["toggle"].toString())
                {
                    auto* view = chat->contacts_->view_;
                    view->scrollTo(ix);
                    auto pos = view->visualRect(ix).center();
                    for (auto type : {QEvent::MouseButtonPress, QEvent::MouseButtonRelease})
                    {
                        QMouseEvent ev(type,
                                       pos,
                                       view->viewport()->mapToGlobal(pos),
                                       Qt::LeftButton,
                                       type == QEvent::MouseButtonPress ? Qt::LeftButton : Qt::NoButton,
                                       Qt::NoModifier);
                        QApplication::sendEvent(view->viewport(), &ev);
                    }
                    break;
                }
            }
        }
        if (cmd["requests"].toBool())
        {
            if (auto* entry = chat->request_banner_->findChild<QPushButton*>("friendRequestEntry"))
            {
                QTimer::singleShot(0, entry, &QPushButton::click);
            }
        }
        if (cmd["accept"].toBool())
        {
            button("acceptFriendRequestButton")->click();
        }
        if (cmd["reject"].toBool())
        {
            button("rejectFriendRequestButton")->click();
        }
        if (cmd["selfProfile"].toBool())
        {
            QTimer::singleShot(0, chat, [chat] { chat->show_user_details(chat->self_user(), QStringLiteral("a")); });
        }
        if (cmd.contains("profileUser"))
        {
            QTimer::singleShot(
                0, chat, [chat, id = cmd["profileUser"].toInteger(), name = cmd["name"].toString()] { chat->show_user_details(id, name); });
        }
        if (cmd["addFriend"].toBool())
        {
            if (auto* add = window.findChild<QAbstractButton*>("profileMessageButton"); add && add->isVisible())
            {
                add->click();
            }
        }
        if (cmd["profile"].toBool())
        {
            QModelIndex index;
            for (int row = 0; row < friends->rowCount(); ++row)
            {
                auto candidate = friends->index(row);
                if (friends->source_index(candidate).isValid())
                {
                    index = candidate;
                    break;
                }
            }
            if (index.isValid())
            {
                auto const id = index.data(user_model::kIdRole).toLongLong();
                auto const name = index.data(user_model::kUsernameRole).toString();
                QTimer::singleShot(0, chat, [chat, id, name] { chat->show_user_details(id, name); });
            }
        }
        if (auto* profile = chat->findChild<QDialog*>("profileDialog"))
        {
            out["media"] = profile_media_rows(*profile);
            out["profile"] = profile->findChild<QLabel*>("profileDialogName")->text();
            auto* editor = profile->findChild<QAbstractButton*>("editUserProfile");
            out["signature"] = profile->findChild<QLabel*>("profileSignatureText")->text();
            out["canEdit"] = editor->isVisible() && editor->isEnabled();
            if (cmd.contains("nickname") && out["canEdit"].toBool())
            {
                QTimer::singleShot(0,
                                   profile,
                                   [nick = cmd["nickname"].toString(), sig = cmd["signature"].toString()]
                                   {
                                       auto* d = qobject_cast<QDialog*>(QApplication::activeModalWidget());
                                       d->findChild<QLineEdit*>("profileNickname")->setText(nick);
                                       d->findChild<QLineEdit*>("profileSignature")->setText(sig);
                                       d->findChild<QDialogButtonBox*>()->button(QDialogButtonBox::Save)->click();
                                   });
                editor->click();
            }
            if (auto* avatar = profile->findChild<QAbstractButton*>("changeAvatarButton"); avatar && avatar->isVisible())
            {
                auto* clear = profile->findChild<QPushButton*>("removeAvatarButton");
                out["avatarEditable"] = avatar->isEnabled();
                out["avatarRemovable"] = clear->isVisible();
                out["avatarStatus"] = profile->findChild<QLabel*>("avatarUploadStatus")->text();
                if (cmd.contains("avatar") && avatar->isEnabled())
                {
                    QTimer::singleShot(0,
                                       profile,
                                       [avatar, path = cmd["avatar"].toString()]
                                       {
                                           QTimer::singleShot(80,
                                                              avatar,
                                                              [path]
                                                              {
                                                                  if (auto* chooser = qobject_cast<QFileDialog*>(QApplication::activeModalWidget()))
                                                                  {
                                                                      if (path.isEmpty())
                                                                      {
                                                                          chooser->reject();
                                                                          return;
                                                                      }
                                                                      chooser->findChild<QLineEdit*>("fileNameEdit")->setText(path);
                                                                      QMetaObject::invokeMethod(chooser, "accept");
                                                                  }
                                                              });
                                           avatar->click();
                                       });
                }
                if (cmd["clearAvatar"].toBool() && clear->isEnabled())
                {
                    clear->click();
                }
            }
            if (auto const key = cmd["avatarUser"].toInteger(); key > 0)
            {
                auto pixmap = chat->avatars().image(key);
                if (!pixmap.isNull())
                {
                    auto image = pixmap.toImage();
                    out["avatarPixel"] = image.pixelColor(image.width() / 2, image.height() / 2).name(QColor::HexArgb);
                }
            }
            auto* remove = profile->findChild<QPushButton*>("removeContactButton");
            out["friend"] = remove && remove->isVisible();
            if (cmd["closeProfile"].toBool())
            {
                profile->reject();
            }
        }
        QJsonArray contacts;
        QJsonObject groups;
        for (int row = 0; row < friends->rowCount(); ++row)
        {
            auto ix = friends->index(row);
            if (ix.data(friend_list_model::kHeaderRole).toBool())
            {
                groups[ix.data().toString()] = ix.data(friend_list_model::kCountRole).toInt();
            }
            else
            {
                contacts.append(ix.data().toString());
            }
        }
        out["names"] = contacts;
        out["groups"] = groups;
        if (auto const key = cmd["searchKey"].toString(); !key.isEmpty())
        {
            QKeyEvent press(QEvent::KeyPress, key == "down" ? Qt::Key_Down : Qt::Key_Return, Qt::NoModifier);
            QApplication::sendEvent(chat->contacts_->search_, &press);
        }
        if (auto const name = cmd["menu"].toString(); !name.isEmpty())
        {
            QTimer::singleShot(100,
                               chat,
                               [name]
                               {
                                   if (auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget()))
                                   {
                                       for (auto* action : menu->actions())
                                       {
                                           if (action->text() == name)
                                           {
                                               menu->setActiveAction(action);
                                               QKeyEvent enter(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
                                               QApplication::sendEvent(menu, &enter);
                                               return;
                                           }
                                       }
                                       menu->close();
                                   }
                               });
            auto* view = chat->contacts_->view_;
            for (int row = 0; row < friends->rowCount(); ++row)
            {
                if (auto const ix = friends->index(row, 0); ix.data().toString() == cmd["menuOn"].toString())
                {
                    QTimer::singleShot(0, chat, [chat, point = view->visualRect(ix).center()] { chat->contacts_->friend_menu(point); });
                    break;
                }
            }
        }
        out["dialog"] = chat->contacts_->dialog_->isVisible();
        auto* contacts_focus = chat->contacts_->dialog_->focusWidget();
        out["focus"] = contacts_focus ? contacts_focus->objectName() : QString{};
        out["activePeer"] = chat->active_peer_;
        out["requestsEntry"] = static_cast<int>(chat->request_banner_->findChildren<QPushButton*>("friendRequestEntry").size());
        out["requests"] = chat->contacts_->incoming_count();
        out["requestBanner"] = !chat->request_banner_->isHidden();
        if (cmd["close"].toBool())
        {
            chat->contacts_->close();
        }
    }
    else if (op == "group")
    {
        auto id = cmd["id"].toInteger();
        QTimer::singleShot(0, chat, [chat, id] { emit chat->members_requested(id, chat->self_user(), "QA"); });
    }
    else if (op == "drawer")
    {
        auto* drawer = chat->drawer_;
        if (cmd["open"].toBool())
        {
            button("mainMenuButton")->click();
        }
        if (cmd["escape"].toBool())
        {
            QKeyEvent press(QEvent::KeyPress, Qt::Key_Escape, Qt::NoModifier);
            QApplication::sendEvent(drawer, &press);
        }
        if (auto const name = cmd["choose"].toString(); !name.isEmpty())
        {
            if (auto* item = drawer->findChild<QAbstractButton*>(name); item && item->isEnabled())
            {
                item->click();
            }
        }
        auto* night = drawer->findChild<QAbstractButton*>("drawerNightMode");
        if (cmd["night"].toBool())
        {
            night->click();
        }
        if (cmd["tapOutside"].toBool())
        {
            QPointF const point(drawer->width() - 20, drawer->height() / 2.0);
            QMouseEvent press(QEvent::MouseButtonPress, point, drawer->mapToGlobal(point), Qt::LeftButton, Qt::LeftButton, Qt::NoModifier);
            QApplication::sendEvent(drawer, &press);
        }
        if (auto const tabs = cmd["tabs"].toInt(); tabs > 0)
        {
            QJsonArray trail;
            for (int i = 0; i < tabs; ++i)
            {
                auto* focused = QApplication::focusWidget();
                QKeyEvent tab(QEvent::KeyPress, Qt::Key_Tab, Qt::NoModifier);
                QApplication::sendEvent(focused ? focused : drawer, &tab);
                auto* now = QApplication::focusWidget();
                trail.append(now && drawer->isAncestorOf(now) ? now->objectName() : QStringLiteral("outside"));
            }
            out["tabs"] = trail;
        }
        out["coversChat"] = drawer->geometry() == chat->rect();
        out["open"] = drawer->is_open();
        out["visible"] = drawer->isVisible();
        out["name"] = drawer->findChild<QLabel*>("drawerAccountName")->text();
        out["night"] = night->isChecked();
        out["dark"] = theme_manager::instance().is_dark();
        out["contactsDialog"] = chat->contacts_->dialog_->isVisible();
    }
    else if (op == "add_contact")
    {
        if (cmd["open"].toBool())
        {
            chat->contacts_->show_add_dialog();
        }
        auto* dialog = window.findChild<QDialog*>("addContactDialog");
        if (dialog && dialog->isVisible())
        {
            if (cmd.contains("text"))
            {
                dialog->findChild<QLineEdit*>("userSearchEdit")->setText(cmd["text"].toString());
            }
            auto* list = dialog->findChild<QListView*>("userList");
            out["height"] = dialog->height();
            out["results"] = list->isVisible() ? list->model()->rowCount() : 0;
            out["intro"] = dialog->findChild<QLabel*>("dialogIntroText")->text();
            if (cmd["close"].toBool())
            {
                dialog->reject();
            }
        }
        out["open"] = dialog && dialog->isVisible();
    }
    else if (op == "join_requests")
    {
        auto* summary = chat->findChild<QPushButton*>("joinRequestSummary");
        out["banner"] = summary && !summary->isHidden() ? summary->accessibleName() : QString{};
        if (cmd["openBanner"].toBool() && summary && !summary->isHidden())
        {
            summary->click();
        }
        auto* page = chat->findChild<QWidget*>("joinRequestsPage");
        out["page"] = page && page->isVisible();
        QJsonArray rows;
        for (auto* row : page ? page->findChildren<request_row*>() : QList<request_row*>{})
        {
            if (cmd.contains("accept") && row->user() == cmd["accept"].toInteger() && !row->resolved())
            {
                row->findChild<QPushButton*>("joinRequestAcceptButton")->click();
            }
            rows.append(QJsonObject{{"user", row->user()},
                                    {"resolved", row->resolved()},
                                    {"detail", row->findChild<QLabel*>("requestDetail")->text()},
                                    {"outcome", row->findChild<QLabel*>("requestOutcome")->text()}});
        }
        out["rows"] = rows;
        if (cmd["close"].toBool())
        {
            chat->groups().close();
        }
    }
    else if (op == "group_membership")
    {
        auto* group = window.findChild<QDialog*>("groupDialog");
        auto* kLeave = group ? group->findChild<QToolButton*>("groupLeaveButton") : nullptr;
        out["canLeave"] = kLeave && kLeave->isEnabled() && kLeave->isVisible();
        if (out["canLeave"].toBool() && cmd["leave"].toBool())
        {
            QTimer::singleShot(0, kLeave, &QToolButton::click);
        }
        if (cmd["openJoin"].toBool())
        {
            if (auto* action = chat->findChild<QAction*>("joinGroupAction"); action && action->isEnabled())
            {
                QTimer::singleShot(0, action, &QAction::trigger);
            }
        }
        auto* dialog = qobject_cast<QDialog*>(QApplication::activeModalWidget());
        out["joinOpen"] = dialog && dialog->objectName() == "joinGroupDialog";
        if (out["joinOpen"].toBool() && cmd.contains("invite"))
        {
            dialog->findChild<QLineEdit*>("joinGroupInput")->setText(cmd["invite"].toString());
            auto* join = dialog->findChild<QPushButton*>("joinGroupButton");
            out["joinSubmitted"] = join && join->isEnabled();
            if (out["joinSubmitted"].toBool())
            {
                join->click();
            }
        }
    }
    else if (op == "group_profile")
    {
        auto* d = window.findChild<QDialog*>("groupDialog");
        out["open"] = d != nullptr;
        if (!d)
        {
            return out;
        }
        if (cmd.contains("width"))
        {
            d->resize(cmd["width"].toInt(), d->height());
        }
        if (cmd.contains("dark"))
        {
            theme_manager::instance().set_appearance(cmd["dark"].toBool() ? chat_appearance::kDark : chat_appearance::kLight);
        }
        auto* announcement = d->findChild<QLabel*>("groupOverviewAnnouncement");
        auto* read_announcement = d->findChild<QPushButton*>("groupReadAnnouncementButton");
        for (auto* heading : d->findChildren<QLabel*>("groupSectionHeading"))
        {
            if (heading->text() == QStringLiteral("群公告"))
            {
                out["announcementHeading"] = heading->isVisible();
            }
        }
        out["announcement"] = announcement->text();
        out["announcementVisible"] = announcement->isVisible();
        out["readAnnouncement"] = read_announcement->isVisible();
        auto const read_point = read_announcement->mapToGlobal(read_announcement->rect().center()) * d->devicePixelRatioF();
        out["readAnnouncementPoint"] = QJsonArray{read_point.x(), read_point.y()};
        out["announcementWidth"] = announcement->width();
        out["announcementHeight"] = announcement->height();
        out["announcementLimit"] = announcement->maximumHeight();
        out["announcementNaturalHeight"] = announcement->heightForWidth(announcement->width());
        out["windowId"] = static_cast<qint64>(d->winId());
        if (cmd["readAnnouncement"].toBool() && read_announcement->isVisible())
        {
            QTimer::singleShot(0, read_announcement, &QPushButton::click);
        }
        if (auto* kFull = d->findChild<QDialog*>("groupAnnouncementDialog"))
        {
            out["fullAnnouncement"] = kFull->findChild<QPlainTextEdit*>()->toPlainText();
            if (cmd["closeAnnouncement"].toBool())
            {
                kFull->reject();
            }
        }
        if (cmd["manage"].toBool())
        {
            d->findChild<QToolButton*>("groupManageButton")->click();
        }
        if (cmd["back"].toBool())
        {
            d->findChild<QToolButton*>("groupProfileBack")->click();
        }
        auto* create_invite = d->findChild<QPushButton*>("groupCreateInviteButton");
        auto* revoke_invite = d->findChild<QPushButton*>("groupRevokeInviteButton");
        out["createInvite"] = create_invite->isVisible();
        out["revokeInvite"] = revoke_invite->isVisible();
        out["copyInvite"] = d->findChild<QPushButton*>("groupCopyInviteButton")->isVisible();
        out["clearAnnouncement"] = d->findChild<QPushButton*>("groupClearAnnouncementButton")->isVisible();
        if (cmd["createInvite"].toBool())
        {
            create_invite->click();
        }
        if (cmd["revokeInvite"].toBool())
        {
            revoke_invite->click();
        }
        auto* description = d->findChild<QLabel*>("groupDescription");
        for (auto* heading : d->findChildren<QLabel*>("groupSectionHeading"))
        {
            if (heading->text() == QStringLiteral("群简介") && heading->isVisible() && description->isVisible())
            {
                out["descriptionHeadingFirst"] = heading->y() < description->y();
                break;
            }
        }
        out["media"] = profile_media_rows(*d);
        if (cmd["close"].toBool())
        {
            d->reject();
        }
        auto* search = d->findChild<QLineEdit*>("groupMemberSearch");
        if (cmd.contains("query"))
        {
            search->setText(cmd["query"].toString());
        }
        auto* list = d->findChild<QListWidget*>("groupMembersList");
        QJsonArray visible;
        for (int i = 0; i < list->count(); ++i)
        {
            if (!list->item(i)->isHidden())
            {
                visible.append(list->item(i)->text());
            }
        }
        out["members"] = visible;
        out["description"] = d->findChild<QLabel*>("groupDescription")->text();
        auto key = cmd["group"].toInteger();
        for (auto [name, id] : {std::pair{"groupImage", -key}, std::pair{"userImage", key}})
        {
            auto pix = chat->avatars().image(id);
            if (!pix.isNull())
            {
                out[name] = pix.toImage().pixelColor(pix.width() / 2, pix.height() / 2).name();
            }
        }
        auto* change = d->findChild<QPushButton*>("changeGroupAvatar");
        out["editable"] = change->isEnabled();
        if (cmd.contains("image") && change->isEnabled())
        {
            QTimer::singleShot(0,
                               d,
                               [d, change, path = cmd["image"].toString()]
                               {
                                   QTimer::singleShot(80,
                                                      d,
                                                      [path]
                                                      {
                                                          if (auto* f = qobject_cast<QFileDialog*>(QApplication::activeModalWidget()))
                                                          {
                                                              f->findChild<QLineEdit*>("fileNameEdit")->setText(path);
                                                              QMetaObject::invokeMethod(f, "accept");
                                                          }
                                                      });
                                   change->click();
                               });
        }
        if (cmd.contains("description") && change->isEnabled())
        {
            QTimer::singleShot(0,
                               d,
                               [d, text = cmd["description"].toString()]
                               {
                                   QTimer::singleShot(40,
                                                      d,
                                                      [text]
                                                      {
                                                          if (auto* input = qobject_cast<QInputDialog*>(QApplication::activeModalWidget()))
                                                          {
                                                              input->setTextValue(text);
                                                              input->accept();
                                                          }
                                                      });
                                   d->findChild<QPushButton*>("editGroupDescription")->click();
                               });
        }
    }
    else if (op == "member_context")
    {
        auto* dialog = window.findChild<QDialog*>("groupDialog");
        if (!dialog)
        {
            return out;
        }
        auto* list = dialog->findChild<QListWidget*>("groupMembersList");
        for (int row = 0; row < list->count(); ++row)
        {
            if (list->item(row)->data(Qt::UserRole).toLongLong() == cmd["member"].toInteger())
            {
                auto* scroll = dialog->findChild<QScrollArea*>("groupOverviewScroll")->verticalScrollBar();
                scroll->setValue(scroll->maximum());
                auto const point = list->visualItemRect(list->item(row)).center();
                QTimer::singleShot(0, list, [list, point] { emit list->customContextMenuRequested(point); });
                out["openRequested"] = true;
                break;
            }
        }
    }
    else if (op == "moderate")
    {
        auto* dialog = window.findChild<QDialog*>("groupDialog");
        out["open"] = dialog != nullptr;
        if (dialog)
        {
            auto* mute = dialog->findChild<QCheckBox*>("groupMuteAll");
            auto* dissolve = dialog->findChild<QPushButton*>("groupDissolveButton");
            out["manager"] = mute->isEnabled();
            out["muted"] = mute->isChecked();
            out["owner"] = dissolve->isEnabled();
            if (cmd["toggle"].toBool())
            {
                mute->click();
            }
            if (cmd["members"].toBool())
            {
                auto* list = dialog->findChild<QListWidget*>("groupMembersList");
                if (cmd["showList"].toBool())
                {
                    auto* scroll = dialog->findChild<QScrollArea*>("groupOverviewScroll")->verticalScrollBar();
                    scroll->setValue(scroll->maximum());
                }
                auto describe = [](QListWidget* entries)
                {
                    QJsonArray rows;
                    for (int row = 0; row < entries->count(); ++row)
                    {
                        auto const* item = entries->item(row);
                        rows.append(QJsonObject{{"id", item->data(Qt::UserRole).toLongLong()},
                                                {"status", item->statusTip()},
                                                {"accessible", item->data(Qt::AccessibleTextRole).toString()},
                                                {"tooltip", item->toolTip()}});
                    }
                    return rows;
                };
                out["list"] = describe(list);
                out["selected"] = list->currentItem() ? list->currentItem()->data(Qt::UserRole).toLongLong() : 0;
                out["scroll"] = dialog->findChild<QScrollArea*>("groupOverviewScroll")->verticalScrollBar()->value();
                out["publish"] = chat->composer_->attachment_button_->isEnabled();
            }
            if (cmd.contains("member"))
            {
                auto* list = dialog->findChild<QListWidget*>("groupMembersList");
                for (int row = 0; row < list->count(); ++row)
                {
                    if (list->item(row)->data(Qt::UserRole).toLongLong() == cmd["member"].toInteger())
                    {
                        list->setCurrentRow(row);
                        auto* control = dialog->findChild<QPushButton*>("groupMemberMuteButton");
                        out["member_enabled"] = control->isEnabled();
                        if (control->isEnabled() && cmd.contains("duration"))
                        {
                            QTimer::singleShot(0,
                                               control,
                                               [choice = cmd["duration"].toInt()]
                                               {
                                                   if (auto* input = qobject_cast<QInputDialog*>(QApplication::activeModalWidget()))
                                                   {
                                                       input->findChild<QComboBox*>()->setCurrentIndex(choice);
                                                       input->accept();
                                                   }
                                               });
                            control->click();
                        }
                        break;
                    }
                }
            }
            if (cmd["dissolve"].toBool() && dissolve->isEnabled())
            {
                QTimer::singleShot(0,
                                   dissolve,
                                   [dissolve]
                                   {
                                       QTimer::singleShot(0,
                                                          dissolve,
                                                          []
                                                          {
                                                              if (auto* confirmation = qobject_cast<QMessageBox*>(QApplication::activeModalWidget()))
                                                              {
                                                                  confirmation->button(QMessageBox::Yes)->click();
                                                              }
                                                          });
                                       dissolve->click();
                                   });
            }
            if (cmd["close"].toBool())
            {
                dialog->reject();
            }
        }
    }
    else if (op == "outbox_retry")
    {
        emit chat->pending_text_action_requested(cmd["id"].toInteger(), false);
    }
    else if (op == "recover_local")
    {
        auto* parent_menu = new QMenu(chat);
        chat->add_local_content(*parent_menu);
        auto* menu = parent_menu->findChild<QMenu*>("unavailableLocalMessages");

        QJsonArray rows;
        for (auto* action : menu->actions())
        {
            rows.append(action->text());
            if (cmd["row"].toString() == action->text() && action->menu())
            {
                for (auto* child : action->menu()->actions())
                {
                    if (child->text() == cmd["action"].toString() && child->isEnabled())
                    {
                        if (child->text() == "删除草稿")
                        {
                            QTimer::singleShot(0, child, &QAction::trigger);
                        }
                        else
                        {
                            child->trigger();
                        }
                        out["triggered"] = true;
                    }
                }
            }
        }
        out["rows"] = rows;
        QTimer::singleShot(0, parent_menu, &QObject::deleteLater);
        out["clipboard"] = QApplication::clipboard()->text();
    }
    else if (op == "pin")
    {
        auto* dialog = window.findChild<QDialog*>("groupDialog");
        if (dialog)
        {
            out["error"] = dialog->findChild<QLabel*>("toastText")->text();
            auto const* pin = dialog->findChild<QPushButton*>("groupOverviewPinned");
            out["pin"] = pin->isVisible() ? pin->text() : QStringLiteral("暂无置顶消息");
            out["announcement"] = dialog->findChild<QLabel*>("groupOverviewAnnouncement")->text();
            if (cmd["close"].toBool())
            {
                dialog->reject();
            }
        }
    }
    else if (op == "queue_file")
    {
        auto const path = cmd["path"].toString();
        auto const conversation = cmd["conv"].toInteger();
        if (cmd["trackReceipt"].toBool())
        {
            controls.attachment_receipts.insert(QFileInfo(path).fileName(), QJsonObject{{"conversation", conversation}});
        }
        chat->send_files(conversation, {path});
    }
    else if (op == "attachment_receipt")
    {
        auto const filename = cmd["filename"].toString();
        auto const receipt = controls.attachment_receipts.value(filename);
        if (cmd["discard"].toBool())
        {
            controls.attachment_receipts.remove(filename);
        }
        if (receipt.contains("id"))
        {
            out["row"] = receipt;
        }
    }
    else if (op == "upload_dialog")
    {
        if (cmd["open"].toBool())
        {
            QTimer::singleShot(0, chat->composer_->attachment_button_, &QToolButton::click);
        }
        auto* dialog = qobject_cast<QFileDialog*>(QApplication::activeModalWidget());
        out["open"] = dialog != nullptr;
        if (dialog && cmd.contains("path"))
        {
            dialog->selectFile(cmd["path"].toString());
            QTimer::singleShot(0, dialog, [dialog] { QMetaObject::invokeMethod(dialog, "accept"); });
        }
    }
    else if (op == "upload")
    {
        auto path = cmd["path"].toString();
        QTimer::singleShot(40,
                           chat,
                           [path]
                           {
                               auto* f = qobject_cast<QFileDialog*>(QApplication::activeModalWidget());
                               if (f)
                               {
                                   f->findChild<QLineEdit*>("fileNameEdit")->setText(path);
                                   QMetaObject::invokeMethod(f, "accept");
                               }
                           });
        chat->choose_attachment(cmd["conv"].toInteger());
    }
    else if (op == "transfers")
    {
        QJsonArray labels, resumable, confirmed;
        for (auto const& task : chat->outgoing_->items())
        {
            if (task.path.isEmpty())
            {
                continue;
            }
            auto const room = chat->conversation(task.conversation);
            auto const name = room && !room->hidden ? room->display_name() : QStringLiteral("会话 #%1").arg(task.conversation);
            auto label = name + QStringLiteral(" · ") + task.filename + QStringLiteral(" · ") +
                         (room && room->speech_blocked() && !task.unavailable ? QStringLiteral("群聊禁言，上传已暂停") : task.error);
            labels << label;
            confirmed << task.confirmed;

            QMenu menu(chat);
            chat->add_upload_actions(menu, task.client_id);
            for (auto* action : menu.actions())
            {
                if (action->text() == QStringLiteral("继续上传") && action->isEnabled())
                {
                    resumable << label;
                }
                if (label != cmd["label"].toString())
                {
                    continue;
                }
                if (action->text() == cmd["action"].toString() && action->isEnabled())
                {
                    action->trigger();
                    out["triggered"] = true;
                    break;
                }
            }
        }
        out["confirmed"] = confirmed;
        out["resumable"] = resumable;
        out["labels"] = labels;
    }
    else if (op == "clear")
    {
        auto id = cmd["conv"].toInteger();
        emit chat->conversation_list_->history_view_requested(id, false);
    }
    else if (op == "confirm")
    {
        auto* box = window.findChild<QMessageBox*>("confirmationDialog");
        out["open"] = box && box->isVisible();
        if (box && box->isVisible() && cmd["cancel"].toBool())
        {
            box->button(QMessageBox::No)->click();
        }
        else if (box && box->isVisible() && cmd["accept"].toBool(true))
        {
            box->button(QMessageBox::Yes)->click();
        }
    }
    else if (op == "edit_message_dialog")
    {
        auto* modal = QApplication::activeModalWidget();
        auto* editor = modal ? modal->findChild<QPlainTextEdit*>("editMessageText") : nullptr;
        auto* save = modal ? modal->findChild<QPushButton*>("editMessageButton") : nullptr;
        out["open"] = editor && save && editor->isVisible();
        if (editor && save && editor->isVisible())
        {
            auto* status = modal->findChild<QLabel*>("editMessageStatus");
            out["reason"] = status && status->isVisible() ? status->text() : QString{};
            out["saveEnabled"] = save->isEnabled();
            if (cmd.contains("text"))
            {
                editor->setPlainText(cmd["text"].toString());
            }
            out["text"] = editor->toPlainText();
            if (cmd["copy"].toBool())
            {
                editor->selectAll();
                editor->copy();
                out["clipboard"] = QApplication::clipboard()->text();
            }
            if (cmd["close"].toBool())
            {
                modal->close();
            }
            else if (cmd["save"].toBool(cmd.contains("text")))
            {
                out["submitted"] = save->isEnabled();
                if (save->isEnabled())
                {
                    QTimer::singleShot(0, save, &QPushButton::click);
                }
            }
        }
    }
    else if (op == "preview")
    {
        auto id = cmd["id"].toInteger(), c = cmd["conv"].toInteger();
        auto const filename = cmd["filename"].toString("inspect.png");
        auto const inline_preview = cmd["inline"].toBool(true);
        QTimer::singleShot(0, chat, [=] { emit chat->attachment_open_requested(c, id, filename, inline_preview); });
    }
    else if (op == "dialogstate")
    {
        auto* d = window.findChild<QDialog*>("attachmentDialog");
        out["shown"] = d && d->isVisible();
        if (d)
        {
            out["status"] = d->findChild<QLabel*>("attachmentStatus")->text();
            auto* image = d->findChild<QLabel*>("attachmentImage");
            out["image"] = image->isVisible() && !image->pixmap().isNull();
            if (cmd["save"].toBool())
            {
                d->findChild<QPushButton*>("saveAttachmentButton")->click();
            }
            auto* f = d->findChild<QFileDialog*>();
            out["chooser"] = f && f->isVisible();
            if (auto path = cmd["destination"].toString(); f && !path.isEmpty())
            {
                f->findChild<QLineEdit*>("fileNameEdit")->setText(path);
                if (cmd["overwrite"].toBool())
                {
                    QTimer::singleShot(0,
                                       f,
                                       []
                                       {
                                           if (auto* box = qobject_cast<QMessageBox*>(QApplication::activeModalWidget()))
                                           {
                                               box->button(QMessageBox::Yes)->click();
                                           }
                                       });
                }
                QMetaObject::invokeMethod(f, "accept");
            }
            if (cmd["close"].toBool())
            {
                d->reject();
            }
        }
        else if (auto* chooser = qobject_cast<QFileDialog*>(QApplication::activeModalWidget()))
        {
            out["chooser"] = chooser->isVisible();
            if (auto const path = cmd["destination"].toString(); !path.isEmpty())
            {
                chooser->findChild<QLineEdit*>("fileNameEdit")->setText(path);
                QMetaObject::invokeMethod(chooser, "accept");
            }
        }
    }
    else if (op == "downloads")
    {
        auto& downloads = window.client_->downloads();
        QJsonArray rows;
        for (auto it = downloads.tasks_.cbegin(); it != downloads.tasks_.cend(); ++it)
        {
            auto const& task = it.value();
            if (cmd.contains("row") && cmd["row"].toInt() == rows.size())
            {
                QMenu menu(chat);
                downloads.add_actions(menu, task.source);
                for (auto* target : menu.actions())
                {
                    if (target->data().toLongLong() != it.key())
                    {
                        continue;
                    }
                    for (auto* action : target->menu()->actions())
                    {
                        if (action->text() == cmd["enabled"].toString())
                        {
                            out["enabled"] = action->isEnabled();
                        }
                        if (action->text() == cmd["action"].toString() && action->isEnabled())
                        {
                            action->trigger();
                            out["triggered"] = true;
                        }
                    }
                }
            }
            rows.append(QJsonObject{{"id", QString::number(it.key())},
                                    {"filename", task.filename},
                                    {"source", QStringLiteral("%1 · 消息 %2").arg(task.source.conversation).arg(task.source.message)},
                                    {"path", task.path},
                                    {"progress", task.progress},
                                    {"status", task.description()}});
        }
        if (cmd.contains("enabled") && !out.contains("enabled"))
        {
            out["enabled"] = false;
        }
        out["rows"] = rows;
    }
    else if (op == "history")
    {
        auto* dialog = window.findChild<QDialog*>("chatHistoryDialog");
        out["open"] = dialog != nullptr;
        if (!dialog && cmd["open"].toBool())
        {
            auto const conversation = cmd["conv"].toInteger();
            QTimer::singleShot(0, chat, [chat, conversation] { emit chat->chat_history_requested(conversation, "QA"); });
        }
        if (dialog)
        {
            auto* tabs = dialog->findChild<QTabBar*>("historyTabs");
            auto* list = dialog->findChild<QListWidget*>("historyList");
            auto* more = dialog->findChild<QPushButton*>("historyMoreButton");
            auto* empty = dialog->findChild<QWidget*>("historyEmpty");
            if (cmd.contains("tab"))
            {
                tabs->setCurrentIndex(cmd["tab"].toInt());
            }
            if (cmd["more"].toBool())
            {
                more->click();
            }
            if (cmd.contains("query"))
            {
                auto* query = dialog->findChild<QLineEdit*>("historySearchEdit");
                query->setText(cmd["query"].toString());
                emit query->returnPressed();
            }
            if (cmd.contains("select"))
            {
                list->setCurrentRow(cmd["select"].toInt());
            }
            if (cmd.contains("scroll"))
            {
                list->verticalScrollBar()->setValue(cmd["scroll"].toInt());
            }
            if (cmd.contains("save"))
            {
                if (auto* item = list->item(cmd["save"].toInt()))
                {
                    list->scrollToItem(item);
                    QTimer::singleShot(0,
                                       list,
                                       [list, row = cmd["save"].toInt()]
                                       {
                                           if (auto* row_item = list->item(row))
                                           {
                                               choose_menu_action(list, list->visualItemRect(row_item).center(), QStringLiteral("另存为"));
                                           }
                                       });
                }
            }
            if (auto* chooser = qobject_cast<QFileDialog*>(QApplication::activeModalWidget()))
            {
                out["choosing"] = true;
                if (cmd.contains("destination"))
                {
                    chooser->findChild<QLineEdit*>("fileNameEdit")->setText(cmd["destination"].toString());
                    QMetaObject::invokeMethod(chooser, "accept");
                }
            }
            if (cmd.contains("copy"))
            {
                if (auto* item = list->item(cmd["copy"].toInt()))
                {
                    list->scrollToItem(item);
                    QApplication::clipboard()->clear();
                    choose_menu_action(list, list->visualItemRect(item).center(), QStringLiteral("复制"));
                    out["copied"] = QApplication::clipboard()->text();
                }
            }
            QJsonArray rows;
            for (int i = 0; i < list->count(); ++i)
            {
                auto* item = list->item(i);
                if (auto const id = item->data(Qt::UserRole).toLongLong())
                {
                    rows.append(QJsonObject{{"id", id}, {"text", item->text()}});
                }
            }
            out["rows"] = rows;
            out["selected"] = list->currentItem() ? list->currentItem()->data(Qt::UserRole).toLongLong() : 0;
            out["scroll"] = list->verticalScrollBar()->value();
            if (cmd["close"].toBool())
            {
                dialog->reject();
            }
            auto const* status = dialog->findChild<QLabel*>("historyStatus");
            out["status"] = status->text();
            out["statusVisible"] = status->isVisible();
            out["widgetRows"] = list->count();
            out["empty"] = empty->isVisible() ? empty->accessibleName() : QString{};
            out["count"] = rows.size();
            out["more"] = more->isVisible();
            if (cmd["activate"].toBool())
            {
                for (int i = 0; i < list->count(); ++i)
                {
                    auto* item = list->item(i);
                    if (item->flags().testFlag(Qt::ItemIsSelectable))
                    {
                        list->scrollToItem(item);
                        choose_menu_action(list, list->visualItemRect(item).center(), QStringLiteral("定位到聊天位置"));
                        break;
                    }
                }
            }
        }
    }
    else if (op == "multi")
    {
        auto* bar = chat->selection_;
        auto* copy = chat->selection_->copy_;
        auto* forward = chat->selection_->forward_;
        if (cmd.contains("seed"))
        {
            QApplication::clipboard()->setText(cmd["seed"].toString());
        }
        if (cmd.contains("cursor"))
        {
            auto cursor = edit->textCursor();
            cursor.setPosition(cmd["cursor"].toInt());
            edit->setTextCursor(cursor);
        }
        if (cmd["older"].toBool())
        {
            view->scrollToTop();
        }
        auto find = [model](QJsonValue const& target)
        {
            if (target.toString() == "pending")
            {
                return model->index(model->rowCount() - 1, 0);
            }
            for (int i = 0; i < model->rowCount(); ++i)
            {
                auto const ix = model->index(i, 0);
                if (ix.data(message_model::kIdRole).toLongLong() == target.toInteger())
                {
                    return ix;
                }
            }
            return QModelIndex{};
        };
        if (cmd.contains("start"))
        {
            auto const ix = find(cmd["start"]);
            view->scrollTo(ix);
            choose_menu_action(view, view->visualRect(ix).center(), QStringLiteral("选择消息"));
        }
        if (cmd.contains("click"))
        {
            auto const ix = find(cmd["click"]);
            if (ix.isValid())
            {
                view->scrollTo(ix);
                QPointF pos(view->visualRect(ix).center());
                auto const mod = cmd["modifier"].toString() == "shift"  ? Qt::ShiftModifier
                                 : cmd["modifier"].toString() == "ctrl" ? Qt::ControlModifier
                                                                        : Qt::NoModifier;
                QMouseEvent press(QEvent::MouseButtonPress, pos, view->viewport()->mapToGlobal(pos.toPoint()), Qt::LeftButton, Qt::LeftButton, mod);
                QApplication::sendEvent(view->viewport(), &press);
                if (cmd.contains("dragTo"))
                {
                    auto dest = find(cmd["dragTo"]);
                    pos = view->visualRect(dest).center();
                    QMouseEvent move(QEvent::MouseMove, pos, view->viewport()->mapToGlobal(pos.toPoint()), Qt::NoButton, Qt::LeftButton, mod);
                    QApplication::sendEvent(view->viewport(), &move);
                }
                QMouseEvent release(QEvent::MouseButtonRelease, pos, view->viewport()->mapToGlobal(pos.toPoint()), Qt::LeftButton, Qt::NoButton, mod);
                QApplication::sendEvent(view->viewport(), &release);
            }
        }
        if (cmd["button"].toBool())
        {
            QApplication::setActiveWindow(&window);
            copy->setFocus();
            copy->click();
            out["buttonFocused"] = copy->hasFocus();
        }
        if (cmd.contains("key"))
        {
            auto const escape = cmd["key"].toString() == "esc";
            auto* recipient = cmd["focused"].toBool() ? QApplication::focusWidget() : view;
            if (recipient)
            {
                QKeyEvent key(QEvent::KeyPress, escape ? Qt::Key_Escape : Qt::Key_C, escape ? Qt::NoModifier : Qt::ControlModifier);
                QApplication::sendEvent(recipient, &key);
            }
        }
        QJsonArray selected, valid;
        for (auto const& index : view->selectionModel()->selectedIndexes())
        {
            selected.append(index.data(message_model::kIdRole).toLongLong());
        }
        for (auto const& index : chat->selection_->selected())
        {
            valid.append(index.data(message_model::kIdRole).toLongLong());
        }
        out["selected"] = selected;
        out["valid"] = valid;
        out["count"] = bar->findChild<QLabel*>("selectedMessageCount")->text();
        out["listHeight"] = view->height();
        out["headerHeight"] = chat->chat_headers_->height();
        out["editorHeight"] = edit->height();
        out["connected"] = chat->connection_available_;
        out["mode"] = view->selectionMode() == QAbstractItemView::ExtendedSelection;
        out["copy"] = copy->isEnabled();
        out["forward"] = forward->isEnabled();
        out["clipboard"] = QApplication::clipboard()->text();
        out["cursor"] = edit->textCursor().position();
        out["draft"] = edit->toPlainText();
        out["markdown"] = button("markdownButton")->isChecked();
        out["reply"] = chat->composer_->reply_to_;
        out["first"] = chat->messages_->first_message_id();
        out["pending"] = model->index(model->rowCount() - 1, 0).data(message_model::kSendStateRole).toInt();
        if (cmd.contains("inspect"))
        {
            auto const index = find(cmd["inspect"]);
            out["selectable"] = index.flags().testFlag(Qt::ItemIsSelectable);
            out["marked"] = view->selectionModel()->isSelected(index);
            out["deleted"] = index.data(message_model::kDeletedRole).toBool();
        }
    }
    else if (op == "poll_ui")
    {
        if (cmd.contains("width"))
        {
            window.resize(cmd["width"].toInt(), 800);
        }
        if (cmd["create"].toBool())
        {
            QTimer::singleShot(0, chat->findChild<QAction*>("createPollAction"), &QAction::trigger);
        }
        if (cmd.contains("open"))
        {
            auto mid = cmd["open"].toInteger();
            QTimer::singleShot(0, chat, [chat, mid] { emit chat->content_requested(chat->active_conversation_, mid, QStringLiteral("poll")); });
        }
        if (cmd.contains("message"))
        {
            auto ix = chat->messages_->message_index(cmd["message"].toInteger());
            auto value = ix.data(message_model::kPollRole).value<chat::poll_summary>();
            out["selection"] = static_cast<qint64>(value.selection);
            out["closed"] = value.closed;
            out["draftChoices"] = ix.data(message_model::kPollDraftRole).toLongLong();
            out["pending"] = ix.data(message_model::kPollPendingRole).toBool();
            if (cmd.contains("vote") && ix.isValid())
            {
                auto* delegate = qobject_cast<message_delegate*>(view->itemDelegate());
                emit delegate->vote_clicked(ix, cmd["vote"].toInteger());
            }
        }
        if (auto* dialog = qobject_cast<QDialog*>(QApplication::activeModalWidget()))
        {
            out["title"] = dialog->windowTitle();
            if (dialog->windowTitle() == QStringLiteral("发起群投票"))
            {
                auto* question = dialog->findChild<QPlainTextEdit*>("pollQuestion");
                out["question"] = question->toPlainText();
                out["editable"] = question->isEnabled();
                out["canSubmit"] = dialog->findChild<QPushButton*>("pollSubmit")->isEnabled();
                if (cmd["tryEdit"].toBool())
                {
                    auto* option = dialog->findChild<QLineEdit*>("pollOption");
                    auto* anonymous = dialog->findChild<QCheckBox*>("pollAnonymous");
                    auto label = option->text();
                    auto checked = anonymous->isChecked();
                    for (auto* field : QList<QWidget*>{question, option, anonymous})
                    {
                        QKeyEvent key(QEvent::KeyPress, field == anonymous ? Qt::Key_Space : Qt::Key_X, Qt::NoModifier, "x");
                        QApplication::sendEvent(field, &key);
                    }
                    out["edited"] =
                        question->toPlainText() != out["question"].toString() || label != option->text() || checked != anonymous->isChecked();
                }
                if (cmd["closeComposer"].toBool())
                {
                    QTimer::singleShot(0, dialog, &QDialog::reject);
                }
                out["feedback"] = dialog->findChild<QLabel*>("pollFeedback")->text();
                if (cmd["retry"].toBool())
                {
                    dialog->findChild<QPushButton*>("pollSubmit")->click();
                }
                if (cmd["nextOption"].toBool())
                {
                    auto fields = dialog->findChildren<QLineEdit*>("pollOption");
                    auto* from = fields.at(1);
                    from->setFocus();
                    QKeyEvent enter(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
                    QApplication::sendEvent(from, &enter);
                    out["advanced"] = dialog->isVisible() && fields.at(2)->hasFocus();
                }
            }
            if (dialog->windowTitle() == QStringLiteral("发起群投票") && cmd.contains("question"))
            {
                dialog->findChild<QPlainTextEdit*>("pollQuestion")->setPlainText(cmd["question"].toString());
                auto values = cmd["options"].toString().split(u'\n');
                if (cmd.contains("anonymous"))
                {
                    dialog->findChild<QCheckBox*>("pollAnonymous")->setChecked(cmd["anonymous"].toBool());
                }
                dialog->findChild<QCheckBox*>("pollMultiple")->setChecked(cmd["multiple"].toBool());
                dialog->findChild<QCheckBox*>("pollQuiz")->setChecked(cmd["quiz"].toBool());
                auto fields = dialog->findChildren<QLineEdit*>("pollOption");
                for (auto* field : fields)
                {
                    field->clear();
                }
                for (int i = 0; i < values.size(); ++i)
                {
                    auto* field = dialog->findChildren<QLineEdit*>("pollOption").at(i);
                    field->setText(values[i]);
                    if (i + 1 == cmd["correct"].toInt())
                    {
                        field->parentWidget()->findChild<QRadioButton*>()->click();
                    }
                }
                if (cmd.contains("explanation"))
                {
                    dialog->findChild<QPlainTextEdit*>("pollExplanation")->setPlainText(cmd["explanation"].toString());
                }
                auto* ok = dialog->findChild<QDialogButtonBox*>()->button(QDialogButtonBox::Ok);
                out["valid"] = ok->isEnabled();
                out["feedback"] = dialog->findChild<QLabel*>("pollFeedback")->text();
                if (cmd["submit"].toBool(true))
                {
                    ok->click();
                }
            }
        }
        if (auto* dialog = chat->poll_page_)
        {
            out["title"] = dialog->windowTitle();
            QJsonArray rows, members;
            int choice = cmd["choice"].toInt(1);
            for (auto* label : dialog->findChildren<QLabel*>())
            {
                out["labels"] = out["labels"].toString() + label->text() + "\n";
                if (label->isVisible() && label->objectName() == "pollGroup")
                {
                    rows.append(label->text() + " · " + label->parentWidget()->findChild<QLabel*>("pollTally")->text());
                }
            }
            for (auto* person : dialog->findChildren<QPushButton*>("pollVoter"))
            {
                if (person->isVisible() && person->property("choice").toInt() == choice)
                {
                    members.append(person->text());
                }
            }
            out["rows"] = rows;
            out["members"] = members;
            if (cmd["collapse"].toBool())
            {
                for (auto* button : dialog->findChildren<QPushButton*>("pollCollapse"))
                {
                    if (button->property("choice").toInt() == choice && button->isVisible())
                    {
                        button->click();
                    }
                }
            }
            auto buttons = dialog->findChildren<QPushButton*>("pollMore");
            for (auto* button : buttons)
            {
                if (button->property("choice").toInt() != choice)
                {
                    continue;
                }
                out["more"] = button->isVisible();
                out["moreText"] = button->text();
                if (cmd["more"].toBool() && button->isVisible())
                {
                    button->click();
                }
            }
            if (cmd["close"].toBool())
            {
                chat->close_poll_results();
            }
        }
    }
    else if (op == "bundle_view")
    {
        out["open"] = false;
        if (cmd.contains("open"))
        {
            auto mid = cmd["open"].toInteger();
            QTimer::singleShot(0, chat, [chat, mid] { emit chat->content_requested(chat->active_conversation_, mid, QStringLiteral("bundle")); });
        }
        if (auto* dialog = qobject_cast<QDialog*>(QApplication::activeModalWidget()); dialog && dialog->windowTitle() == QStringLiteral("聊天记录"))
        {
            out["open"] = true;
            auto entries = dialog->findChildren<QWidget*>(QStringLiteral("bundleEntry"));
            out["count"] = entries.size();
            QJsonArray attachment_heights;
            for (auto* entry : entries)
            {
                if (auto* file = entry->findChild<QPushButton*>("snapshotAttachment"))
                {
                    attachment_heights.append(file->height());
                }
            }
            out["attachmentHeights"] = attachment_heights;
            if (cmd.contains("attachment_row"))
            {
                auto* button = entries.at(cmd["attachment_row"].toInt())->findChild<QPushButton*>("snapshotAttachment");
                if (button)
                {
                    QTimer::singleShot(0, button, &QPushButton::click);
                }
            }
            auto bodies = dialog->findChildren<QTextBrowser*>(QStringLiteral("snapshotBody"));
            if (!bodies.isEmpty())
            {
                out["body"] = bodies.front()->toPlainText();
            }
            auto* scroll = dialog->findChild<QScrollArea*>()->verticalScrollBar();
            if (cmd.contains("scroll"))
            {
                scroll->setValue(cmd["scroll"].toInt());
            }
            out["scroll"] = scroll->value();
            out["limit"] = scroll->maximum();
            for (auto* button : dialog->findChildren<QPushButton*>())
            {
                if (button->text() == QStringLiteral("加载更多"))
                {
                    out["more"] = button->isVisible() && button->isEnabled();
                    if (cmd["more"].toBool() && out["more"].toBool())
                    {
                        button->click();
                    }
                }
            }
            if (cmd["close"].toBool())
            {
                dialog->reject();
            }
        }
    }
    else if (op == "forward_picker")
    {
        out["open"] = false;
        if (cmd["open"].toBool())
        {
            QTimer::singleShot(0, chat->selection_->forward_, &QToolButton::click);
        }
        if (auto* dialog = qobject_cast<QDialog*>(QApplication::activeModalWidget());
            dialog && dialog->isVisible() && dialog->windowTitle() == QStringLiteral("选择转发目标"))
        {
            out["open"] = true;
            auto* list = dialog->findChild<QListWidget*>("forwardTargets");
            if (cmd.contains("search"))
            {
                dialog->findChild<QLineEdit*>("forwardSearch")->setText(cmd["search"].toString());
            }
            QJsonArray names;
            for (int i = 0; i < list->count(); ++i)
            {
                names.append(list->item(i)->text());
            }
            out["names"] = names;
            out["methods"] = dialog->findChild<QPushButton*>("bundleMode") != nullptr;
            if (cmd.contains("target") || cmd.contains("peer"))
            {
                for (int i = 0; i < list->count(); ++i)
                {
                    if (cmd.contains("peer") ? list->item(i)->data(Qt::UserRole + 1).toLongLong() == cmd["peer"].toInteger()
                                             : list->item(i)->data(Qt::UserRole).toLongLong() == cmd["target"].toInteger())
                    {
                        list->setCurrentRow(i);
                        if (cmd["bundle"].toBool())
                        {
                            dialog->findChild<QPushButton*>("bundleMode")->click();
                        }
                        auto* confirm = dialog->findChild<QDialogButtonBox*>()->button(QDialogButtonBox::Ok);
                        out["confirmed"] = confirm->isEnabled();
                        QTimer::singleShot(0, confirm, &QPushButton::click);
                        break;
                    }
                }
            }
            if (cmd["cancel"].toBool())
            {
                dialog->findChild<QDialogButtonBox*>()->button(QDialogButtonBox::Cancel)->click();
            }
        }
        if (cmd.contains("available"))
        {
            auto* conversations = static_cast<conversation_model*>(conv->model());
            out["available"] = conversations->index_for_conversation(cmd["available"].toInteger()).isValid();
        }
        if (cmd.contains("fence"))
        {
            window.client_->set_typing(cmd["fence"].toInteger(), false);
        }
    }
    else if (op == "message_menu")
    {
        if (cmd.contains("open"))
        {
            QModelIndex index;
            for (int row = 0; row < model->rowCount(); ++row)
            {
                auto const candidate = model->index(row, 0);
                if (candidate.data(message_model::kIdRole).toLongLong() == cmd["open"].toInteger())
                {
                    index = candidate;
                    break;
                }
            }
            view->scrollTo(index);
            QTimer::singleShot(0, view, [view, pos = view->visualRect(index).center()] { emit view->customContextMenuRequested(pos); });
        }
        if (auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget()))
        {
            out["open"] = true;
            auto trigger = [menu](QString const& label)
            {
                for (auto* action : menu->actions())
                {
                    if (action->text() == label)
                    {
                        menu->setActiveAction(action);
                        QKeyEvent key(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
                        QApplication::sendEvent(menu, &key);
                        break;
                    }
                }
            };
            QJsonArray actions;
            for (auto* item : menu->actions())
            {
                if (item->isVisible())
                {
                    actions.append(item->text());
                }
            }
            out["actions"] = actions;
            if (cmd.contains("action"))
            {
                QTimer::singleShot(0, menu, [trigger, label = cmd["action"].toString()] { trigger(label); });
            }
            if (cmd["forward"].toBool())
            {
                QTimer::singleShot(0, menu, [trigger] { trigger(QStringLiteral("转发")); });
            }
            else if (cmd["copy"].toBool())
            {
                trigger(QStringLiteral("复制"));
            }
        }
        out["clipboard"] = QApplication::clipboard()->text();
    }
    else if (op == "bookmark_menu")
    {
        for (int i = 0; i < model->rowCount(); ++i)
        {
            auto const index = model->index(i, 0);
            if (index.data(message_model::kIdRole).toLongLong() != cmd["message"].toInteger())
            {
                continue;
            }
            auto const label = cmd["action"].toString();
            view->scrollTo(index);
            QTimer watch;
            watch.setInterval(10);
            QObject::connect(&watch,
                             &QTimer::timeout,
                             view,
                             [&out, label]
                             {
                                 if (auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget()))
                                 {
                                     for (auto* action : menu->actions())
                                     {
                                         if (action->text() == label && action->isEnabled())
                                         {
                                             out["action"] = label;
                                             menu->setActiveAction(action);
                                             QKeyEvent key(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier);
                                             QApplication::sendEvent(menu, &key);
                                             return;
                                         }
                                     }
                                 }
                             });
            QTimer deadline;
            deadline.setSingleShot(true);
            QObject::connect(&deadline,
                             &QTimer::timeout,
                             view,
                             []
                             {
                                 if (auto* menu = QApplication::activePopupWidget())
                                 {
                                     menu->close();
                                 }
                             });
            deadline.start(std::clamp(cmd["wait_ms"].toInt(3000), 1, 6000));
            watch.start();
            emit view->customContextMenuRequested(view->visualRect(index).center());
            break;
        }
    }
    else if (op == "bookmarks")
    {
        if (cmd["open"].toBool())
        {
            QTimer::singleShot(0,
                               chat,
                               [&window, chat]
                               {
                                   QTimer::singleShot(0,
                                                      &window,
                                                      [&window]
                                                      {
                                                          auto* open = window.findChild<QPushButton*>("profileBookmarks");
                                                          if (open)
                                                          {
                                                              open->click();
                                                          }
                                                      });
                                   chat->show_user_details(chat->self_user(), chat->self_username_);
                               });
        }
        auto* dialog = window.findChild<QDialog*>("bookmarksDialog");
        if (dialog && dialog->isVisible())
        {
            auto* list = dialog->findChild<QListWidget*>("bookmarkResults");
            if (cmd.contains("query"))
            {
                dialog->findChild<QLineEdit*>("bookmarkQuery")->setText(cmd["query"].toString());
            }
            if (cmd.contains("select"))
            {
                for (int i = 0; i < list->count(); ++i)
                {
                    auto* item = list->item(i);
                    if (item->data(preview_role::kMessage).toLongLong() == cmd["select"].toInteger())
                    {
                        list->setCurrentItem(item);
                        break;
                    }
                }
            }
            auto* more = button("moreBookmarks");
            const bool can_locate = list->currentItem() && list->currentItem()->data(preview_role::kConversation).toLongLong();
            if (cmd["more"].toBool())
            {
                more->click();
            }
            if (cmd["locate"].toBool())
            {
                QTimer::singleShot(0,
                                   list,
                                   [list]
                                   {
                                       if (auto* row = list->currentItem())
                                       {
                                           emit list->itemActivated(row);
                                       }
                                   });
            }
            if (cmd["remove"].toBool())
            {
                if (auto const* row = list->currentItem())
                {
                    list->scrollToItem(row);
                    choose_menu_action(list, list->visualItemRect(row).center(), QStringLiteral("取消收藏"));
                }
            }
            QJsonArray rows;
            for (int i = 0; i < list->count(); ++i)
            {
                auto* item = list->item(i);
                rows.append(QJsonObject{{"id", item->data(preview_role::kMessage).toLongLong()},
                                        {"conversation", item->data(preview_role::kConversation).toLongLong()},
                                        {"summary", item->text()}});
            }
            out["open"] = true;
            out["rows"] = rows;
            out["more"] = more->isVisible();
            out["locate"] = can_locate;
            out["selected"] = list->currentItem() ? list->currentItem()->data(preview_role::kMessage).toLongLong() : 0;
            out["status"] = dialog->findChild<QLabel*>("bookmarkStatus")->text();
            if (cmd["close"].toBool())
            {
                dialog->reject();
            }
        }
    }
    else if (op == "searchui")
    {
        if (cmd["open"].toBool())
        {
            auto* search = window.findChild<QAction*>(cmd["inConversation"].toBool() ? "messageSearchAction" : "globalSearchAction");
            QTimer::singleShot(0, search, &QAction::trigger);
        }
        auto* d = qobject_cast<QDialog*>(QApplication::activeModalWidget());
        if (d && cmd["inConversation"].toBool())
        {
            auto* input = d->findChild<QLineEdit*>("messageSearchEdit");
            auto* results = d->findChild<QListView*>("messageSearchResults");
            if (input && results)
            {
                out["open"] = true;
                if (cmd.contains("query"))
                {
                    input->setText(cmd["query"].toString());
                    d->findChild<QPushButton*>("searchMessagesButton")->click();
                }
                QJsonArray ids;
                for (int i = 0; i < results->model()->rowCount(); ++i)
                {
                    const auto row = results->model()->index(i, 0);
                    const auto id = row.data(message_model::kIdRole).toLongLong();
                    ids.append(id);
                    if (id == cmd["inspect"].toInteger())
                    {
                        out["read"] = row.data(message_model::kReadRole).toBool();
                    }
                }
                out["ids"] = ids;
                if (cmd["close"].toBool())
                {
                    d->reject();
                }
            }
        }
        else if (d)
        {
            auto* l = d->findChild<QListWidget*>("globalSearchResults");
            auto* q = d->findChild<QLineEdit*>("globalSearchQuery");
            auto* ctx = d->findChild<QListView*>("searchContextMessages");
            if (l && q && ctx)
            {
                auto* mentions = d->findChild<QCheckBox*>("searchMentionsMe");
                if (cmd["filters"].toBool() && !mentions->isVisible())
                {
                    d->findChild<QPushButton*>("toggleSearchFilters")->click();
                }
                if (cmd.contains("mentions"))
                {
                    mentions->setChecked(cmd["mentions"].toBool());
                }
                if (cmd.contains("dates"))
                {
                    auto mode = cmd["dates"].toString();
                    if (mode == "valid")
                    {
                        d->findChild<QComboBox*>("searchPeriod")->setCurrentIndex(3);
                    }
                    auto* dates = d->findChild<QComboBox*>("searchPeriod")->parentWidget();
                    for (auto* check : dates->findChildren<QCheckBox*>())
                    {
                        if (check->text() == "起始日" || check->text() == "结束日")
                        {
                            check->setChecked(true);
                        }
                    }
                    auto edits = dates->findChildren<QDateEdit*>();
                    if (mode == "valid")
                    {
                        edits[0]->setDate(QDate::currentDate().addDays(-3));
                        edits[1]->setDate(QDate::currentDate());
                    }
                    else
                    {
                        edits[1]->setDate(QDate::currentDate().addDays(-7));
                    }
                }
                out["filterError"] = d->findChild<QLabel*>("globalSearchFilterError")->text();
                auto* sender = d->findChild<QComboBox*>("searchSender");
                if (cmd.contains("sender"))
                {
                    int index = cmd["sender"].toInteger() == 0 ? 0 : sender->findData(cmd["sender"].toInteger());
                    if (index >= 0)
                    {
                        sender->setCurrentIndex(index);
                        emit sender->activated(index);
                    }
                }
                if (cmd.contains("findSender"))
                {
                    auto const term = cmd["findSender"].toString();
                    QTimer::singleShot(0,
                                       sender,
                                       [sender, term]
                                       {
                                           QTimer::singleShot(100,
                                                              sender,
                                                              [term]
                                                              {
                                                                  if (auto* prompt = qobject_cast<QInputDialog*>(QApplication::activeModalWidget()))
                                                                  {
                                                                      prompt->setTextValue(term);
                                                                      prompt->accept();
                                                                  }
                                                              });
                                           auto index = sender->findData(qint64(-1));
                                           sender->setCurrentIndex(index);
                                           emit sender->activated(index);
                                       });
                }
                out["sender"] = sender->currentData().toLongLong();
                out["mentions"] = mentions->isChecked();
                out["open"] = true;
                out["status"] = d->findChild<QLabel*>("globalSearchStatus")->text();
                for (auto* b : d->findChildren<QPushButton*>())
                {
                    if (b->text() == "加载更多")
                    {
                        out["more"] = b->isVisible();
                    }
                }
                if (cmd.contains("category"))
                {
                    d->findChild<QComboBox*>("searchCategory")->setCurrentIndex(cmd["category"].toInt());
                }
                auto* scopes = d->findChild<QComboBox*>("searchConversation");
                if (cmd.contains("conversation"))
                {
                    auto const id = cmd["conversation"].toInteger();
                    auto const index = id ? scopes->findData(id) : 0;
                    if (index >= 0)
                    {
                        scopes->setCurrentIndex(index);
                        out["scope"] = true;
                    }
                }
                QJsonArray scope_ids;
                for (int i = 0; i < scopes->count(); ++i)
                {
                    scope_ids << scopes->itemData(i).toLongLong();
                }
                out["scopes"] = scope_ids;
                out["selected_scope"] = scopes->currentData().toLongLong();
                if (cmd.contains("query"))
                {
                    q->setText(cmd["query"].toString());
                }
                if ((cmd.contains("query") && !cmd["type_only"].toBool()) || cmd["submit"].toBool())
                {
                    QMetaObject::invokeMethod(q, "returnPressed");
                }
                if (cmd["more"].toBool() || cmd["back"].toBool())
                {
                    for (auto* b : d->findChildren<QPushButton*>())
                    {
                        if (b->isVisible() && b->text() == (cmd["more"].toBool() ? "加载更多" : "返回搜索结果"))
                        {
                            b->click();
                        }
                    }
                }
                if (cmd.contains("row"))
                {
                    int i = cmd["row"].toInt();
                    if (i < l->count())
                    {
                        auto* it = l->item(i);
                        l->scrollToItem(it);
                        l->setCurrentItem(it);
                        if (cmd["enter"].toBool())
                        {
                            emit l->itemClicked(it);
                        }
                    }
                }
                QJsonArray ids, snips, heights;
                for (int i = 0; i < l->count(); ++i)
                {
                    ids << l->item(i)->data(preview_role::kMessage).toLongLong();
                    snips << l->item(i)->text();
                    heights << l->sizeHintForRow(i);
                }
                out["ids"] = ids;
                out["snips"] = snips;
                out["heights"] = heights;
                out["scroll"] = l->verticalScrollBar()->value();
                out["row"] = l->row(l->currentItem());
                out["focus"] = d->focusWidget() ? d->focusWidget()->objectName() : QString{};
                out["ctx"] = ctx->isVisible();
                QJsonArray context_ids;
                for (int i = 0; i < ctx->model()->rowCount(); ++i)
                {
                    auto const row = ctx->model()->index(i, 0);
                    auto const id = row.data(message_model::kIdRole).toLongLong();
                    context_ids.append(id);
                    if (cmd["inspect"].toInteger() == id)
                    {
                        out["body"] = row.data(message_model::kTextRole).toString();
                        out["quote"] = row.data(message_model::kReplyTextRole).toString();
                        out["deleted"] = row.data(message_model::kDeletedRole).toBool();
                        out["outgoing"] = row.data(message_model::kOutgoingRole).toBool();
                        out["read"] = row.data(message_model::kReadRole).toBool();
                        out["pollRevision"] = static_cast<qint64>(row.data(message_model::kPollRole).value<chat::poll_summary>().revision);
                    }
                }
                out["contextIds"] = context_ids;
                out["count"] = ctx->model()->rowCount();
                out["anchor"] = ctx->currentIndex().data(message_model::kIdRole).toLongLong();
                out["selected"] = l->currentItem() ? l->currentItem()->data(preview_role::kMessage).toLongLong() : 0;
                if (cmd["close"].toBool())
                {
                    d->reject();
                }
            }
        }
    }
    else if (op == "sidebar_action")
    {
        auto* cm = static_cast<conversation_model*>(conv->model());
        auto label = cmd["action"].toString();
        auto folder = cmd["folder"];
        auto index = cm->index_for_conversation(cmd["conversation"].toInteger());
        if (!folder.isUndefined())
        {
            for (int row = 0; row < cm->rowCount(); ++row)
            {
                auto ix = cm->index(row, 0);
                if (ix.data(conversation_model::kFolderHeaderRole).toBool() &&
                    ix.data(conversation_model::kFolderRole).toLongLong() == folder.toInteger())
                {
                    index = ix;
                    break;
                }
            }
        }
        if (index.isValid())
        {
            auto pos = conv->visualRect(index).center();
            auto global = conv->viewport()->mapToGlobal(pos);
            out["point"] = QJsonArray{global.x(), global.y()};
            out["membership"] = index.data(conversation_model::kFolderRole).toLongLong();
            if (cmd["open"].toBool())
            {
                QTimer::singleShot(0, conv, [conv, pos] { emit conv->customContextMenuRequested(pos); });
            }
            if (!label.isEmpty())
            {
                QTimer::singleShot(
                    0, conv, [conv, pos, label, child = cmd["destination"].toString()] { choose_menu_action(conv, pos, label, child); });
            }
        }
        else if (!label.isEmpty())
        {
            QTimer::singleShot(0, conv, [conv, label] { choose_menu_action(conv, QPoint(0, -1), label); });
        }
    }
    else if (op == "mention")
    {
        auto* menu = window.findChild<QToolButton*>("mentionMemberButton")->menu();
        menu->aboutToShow();
        QJsonArray labels;
        for (auto* item : menu->actions())
        {
            labels.append(item->text());
            if (cmd["choose"].toString() == item->text())
            {
                item->trigger();
            }
        }
        out["labels"] = labels;
    }
    else if (op == "toggle_folder")
    {
        auto* cm = static_cast<conversation_model*>(conv->model());
        for (int row = 0; row < cm->rowCount(); ++row)
        {
            auto index = cm->index(row, 0);
            if (index.data(conversation_model::kFolderHeaderRole).toBool() &&
                index.data(conversation_model::kFolderRole).toLongLong() == cmd["folder"].toInteger())
            {
                auto* delegate = static_cast<conversation_delegate*>(conv->itemDelegate());
                emit delegate->body_clicked(index);
                break;
            }
        }
    }
    else if (op == "sidebar_search")
    {
        auto* input = window.findChild<QLineEdit*>("conversationSearchEdit");
        if (cmd.contains("query"))
        {
            input->setText(cmd["query"].toString());
        }
        auto* results = window.findChild<QListWidget*>("sidebarSearchResults");
        QJsonArray ids;
        bool more = false;
        if (results->isVisible())
        {
            for (int row = 0; row < results->count(); ++row)
            {
                auto* item = results->item(row);
                auto const id = item->data(preview_role::kMessage).toLongLong();
                if (id)
                {
                    ids.append(id);
                }
                if (item->data(preview_role::kMore).toBool())
                {
                    more = true;
                    if (cmd["open"].toBool())
                    {
                        QTimer::singleShot(0, results, [results, row] { emit results->itemActivated(results->item(row)); });
                    }
                }
            }
        }
        const auto* empty = results->findChild<QWidget*>("sidebarSearchEmpty");
        auto const* inline_status = window.findChild<QLabel*>("sidebarSearchStatus");
        out["status"] = empty && empty->isVisible()                   ? empty->accessibleName()
                        : inline_status && inline_status->isVisible() ? inline_status->text()
                                                                      : QString{};
        out["rows"] = results->count();
        out["ids"] = ids;
        out["more"] = more;
        out["rooms"] = conv->isVisible();
        out["query"] = input->text();
        out["resultsFocused"] = results->window()->focusWidget() == results;
        out["currentRow"] = results->currentRow();
        if (auto const key = cmd["key"].toString(); !key.isEmpty())
        {
            auto const code = key == "down" ? Qt::Key_Down : key == "enter" ? Qt::Key_Return : Qt::Key_Escape;
            QTimer::singleShot(0,
                               input,
                               [input, code]
                               {
                                   QKeyEvent press(QEvent::KeyPress, code, Qt::NoModifier);
                                   QApplication::sendEvent(input, &press);
                               });
        }
    }
    else if (op == "filter")
    {
        if (cmd.contains("query"))
        {
            window.findChild<QLineEdit*>("conversationSearchEdit")->setText(cmd["query"].toString());
        }
        QJsonArray names;
        auto* directory = window.findChild<QListWidget*>("sidebarSearchResults");
        if (directory && directory->isVisible())
        {
            for (int i = 0; i < directory->count(); ++i)
            {
                if (directory->item(i)->data(preview_role::kDirectory).toLongLong())
                {
                    names << directory->item(i)->text();
                }
            }
        }
        else if (conv->isVisible())
        {
            for (int i = 0; i < conv->model()->rowCount(); ++i)
            {
                if (!conv->isRowHidden(i))
                {
                    names << conv->model()->index(i, 0).data().toString();
                }
            }
        }
        out["names"] = names;
        auto const section = chat->conversation_list_->delegate_->section_row_;
        int position = -1;
        for (int i = 0, shown = 0; section >= 0 && i < conv->model()->rowCount(); ++i)
        {
            if (i == section)
            {
                position = shown;
                break;
            }
            shown += !conv->isRowHidden(i);
        }
        out["section"] = position;
        auto* add_friend = conv->findChild<QPushButton*>("emptyAddFriendButton");
        out["emptyActions"] = add_friend && add_friend->isVisible();
        if (cmd["emptyAddFriend"].toBool() && add_friend && add_friend->isVisible())
        {
            add_friend->click();
        }
    }
    else if (op == "download_barrier")
    {
        auto& barrier = controls.download;
        if (cmd["hold"].toBool())
        {
            barrier.held = true;
        }
        if (cmd["release"].toBool())
        {
            barrier.release([&window](qint64 id, quint64 attempt, QString const& error) { window.client_->downloads().finish(id, attempt, error); });
        }
        out["pending"] = barrier.completion.has_value();
    }
    else if (op == "text_save_barrier")
    {
        auto& barrier = controls.text_save;
        if (cmd["hold"].toBool())
        {
            barrier.held = true;
        }
        if (cmd["release"].toBool())
        {
            barrier.release([chat](qint64 id, QString error) { chat->composer_->finish_text_save(id, std::move(error)); });
        }
        out["pending"] = barrier.completion.has_value();
        if (barrier.completion)
        {
            out["error"] = std::get<1>(*barrier.completion);
        }
    }
    else if (op == "windows")
    {
        QJsonArray visible;
        for (auto* dialog : window.findChildren<QDialog*>())
        {
            if (dialog->isVisible())
            {
                visible.append(dialog->objectName());
            }
        }
        out["visible"] = visible;
        if (auto* devices = window.findChild<QPushButton*>("settingsDevicesButton"))
        {
            out["devicesEnabled"] = devices->isEnabled();
        }
        if (auto* bookmarks = window.findChild<QPushButton*>("profileBookmarks"))
        {
            out["bookmarksEnabled"] = bookmarks->isEnabled();
        }
        if (cmd["settings"].toBool())
        {
            QTimer::singleShot(0, &window, [&window] { window.show_settings(); });
        }
        auto* group = window.findChild<group_dialog*>("groupDialog");
        if (group && cmd.contains("member"))
        {
            QTimer::singleShot(
                0, group, [group, user = cmd["member"].toInteger(), name = cmd["name"].toString()] { emit group->user_requested(user, name); });
        }
        auto* message = window.findChild<QAbstractButton*>("profileMessageButton");
        if (message && message->isVisible() && cmd["message"].toBool())
        {
            QTimer::singleShot(0, message, &QAbstractButton::click);
        }
    }
    else if (op == "logout")
    {
        window.logout();
    }
    else if (op == "quit")
    {
        QTimer::singleShot(0, qApp, &QApplication::quit);
    }
    else if (op == "reply_to")
    {
        for (int i = 0; i < model->rowCount(); ++i)
        {
            auto const idx = model->index(i, 0);
            if (idx.data(message_model::kIdRole).toLongLong() == cmd["id"].toInteger())
            {
                view->scrollTo(idx);
                choose_menu_action(view, view->visualRect(idx).center(), QStringLiteral("回复"));
                break;
            }
        }
        out["reply"] = button("cancelReplyButton")->isVisible();
    }
    else if (op == "reaction")
    {
        auto const index = chat->messages_->message_index(cmd["id"].toInteger());
        out["shown"] = index.isValid();
        QJsonArray groups;
        for (auto const& reaction : index.data(message_model::kReactionsRole).value<QList<reaction_data>>())
        {
            QJsonArray users;
            for (auto const user : reaction.users)
            {
                users.append(user);
            }
            groups.append(QJsonObject{{"emoji", reaction.emoji}, {"users", users}});
        }
        out["groups"] = groups;
        if (index.isValid() && cmd.contains("choose"))
        {
            view->scrollTo(index);
            choose_menu_action(view, view->visualRect(index).center(), QStringLiteral("表情回应"), cmd["choose"].toString());
        }
    }
    else if (op == "mention_tag")
    {
        auto* tag = chat->composer_->mention_all_button_;
        if (cmd["remove"].toBool() && tag->isChecked())
        {
            tag->click();
        }
        if (cmd["add"].toBool())
        {
            auto* menu = chat->composer_->mention_button_->menu();
            emit menu->aboutToShow();
            for (auto* action : menu->actions())
            {
                if (action->text() == QStringLiteral("@所有人"))
                {
                    action->trigger();
                }
            }
        }
        out["checked"] = tag->isChecked();
    }
    else if (op == "draft")
    {
        if (cmd["focus"].toBool())
        {
            edit->setFocus();
        }
        if (cmd.contains("markdown"))
        {
            button("markdownButton")->setChecked(cmd["markdown"].toBool());
        }
        edit->setPlainText(cmd["text"].toString());
    }
    else if (op == "desktop_environment")
    {
        auto geometry = [](QWidget const* widget) -> QJsonArray
        {
            if (!widget || !widget->isVisible())
            {
                return {};
            }
            auto const point = widget->mapToGlobal(QPoint{});
            return {point.x(), point.y(), widget->width(), widget->height()};
        };
        out["platform"] = QGuiApplication::platformName();
        out["dpr"] = window.devicePixelRatioF();
        out["qt"] = QString::fromLatin1(qVersion());
        out["im"] = qEnvironmentVariable("QT_IM_MODULE");
        out["preedit"] = edit->textCursor().block().layout()->preeditAreaText();
        out["window"] = geometry(&window);
        out["windowId"] = static_cast<qint64>(window.winId());
        out["minimum"] = QJsonArray{window.minimumWidth(), window.minimumHeight()};
        out["minimized"] = window.isMinimized();
        if (auto* modal = QApplication::activeModalWidget())
        {
            out["modalId"] = static_cast<qint64>(modal->winId());
            out["modalType"] = modal->objectName();
            out["modalTitle"] = modal->windowTitle();
            out["saveAttachment"] = geometry(modal->findChild<QWidget*>("saveAttachmentButton"));
            out["editMessage"] = geometry(modal->findChild<QWidget*>("editMessageText"));
            out["saveEdit"] = geometry(modal->findChild<QWidget*>("editMessageButton"));
            out["screenshotPreview"] = geometry(modal->findChild<QWidget*>("screenshotPreview"));
            if (auto* preview = modal->findChild<QLabel*>("screenshotPreview"); preview && !preview->pixmap().isNull())
            {
                out["previewSize"] = QJsonArray{preview->pixmap().width(), preview->pixmap().height()};
            }
            for (auto* button : modal->findChildren<QPushButton*>())
            {
                if (button->text() == "发送截图")
                {
                    out["confirmCapture"] = geometry(button);
                }
            }
        }
        if (auto* menu = qobject_cast<QMenu*>(QApplication::activePopupWidget()))
        {
            QJsonObject actions;
            for (auto* action : menu->actions())
            {
                auto const rect = menu->actionGeometry(action);
                auto const point = menu->mapToGlobal(rect.topLeft());
                actions[action->text()] = QJsonArray{point.x(), point.y(), rect.width(), rect.height()};
            }
            out["actions"] = actions;
        }
        if (auto* popup = QApplication::activePopupWidget(); popup && popup->objectName() == "emojiPicker")
        {
            out["emojiFirst"] = geometry(popup->findChild<QWidget*>("emojiChoice"));
        }
        out["focus"] = QApplication::focusWidget() ? QApplication::focusWidget()->objectName() : QString{};
        out["windowFocus"] = window.focusWidget() ? window.focusWidget()->objectName() : QString{};
        out["colorScheme"] = static_cast<int>(QGuiApplication::styleHints()->colorScheme());
        out["themeCanvas"] = theme_manager::instance().color(QStringLiteral("canvas")).name();
        for (auto const* name : {"historyDownButton",
                                 "chatHeaderButton",
                                 "mainMenuButton",
                                 "windowMinimizeButton",
                                 "windowResizeGrip",
                                 "screenshotButton",
                                 "sendAttachmentButton",
                                 "emojiButton"})
        {
            out[name] = geometry(window.findChild<QWidget*>(name));
        }
        out["viewport"] = geometry(view->viewport());
        auto const* scrollbar = view->findChild<QScrollBar*>("messageScrollOverlay");
        out["scrollbar"] = geometry(scrollbar);
        if (scrollbar->isVisible())
        {
            QStyleOptionSlider option;
            scrollbar->initStyleOption(&option);
            auto const rect = scrollbar->style()->subControlRect(QStyle::CC_ScrollBar, &option, QStyle::SC_ScrollBarSlider, scrollbar);
            auto const point = scrollbar->mapToGlobal(rect.topLeft());
            out["thumb"] = QJsonArray{point.x(), point.y(), rect.width(), rect.height()};
        }
        out["editor"] = geometry(edit);
        if (auto const index = view->indexAt(view->viewport()->rect().center()); index.isValid())
        {
            auto const rect = view->visualRect(index).intersected(view->viewport()->rect());
            auto const point = view->viewport()->mapToGlobal(rect.topLeft());
            out["message"] = QJsonArray{point.x(), point.y(), rect.width(), rect.height()};
            out["messageId"] = index.data(message_model::kIdRole).toLongLong();
        }
        for (int i = model->rowCount() - 1; i >= 0; --i)
        {
            auto const index = model->index(i, 0);
            if (index.data(message_model::kIdRole).toLongLong() > 0)
            {
                auto const rect = view->visualRect(index).intersected(view->viewport()->rect());
                if (!rect.isEmpty())
                {
                    auto const point = view->viewport()->mapToGlobal(rect.topLeft());
                    out["tailMessage"] = QJsonArray{point.x(), point.y(), rect.width(), rect.height()};
                }
                break;
            }
        }
        if (auto index = static_cast<conversation_model*>(conv->model())->index_for_conversation(cmd["conversation"].toInteger()); index.isValid())
        {
            auto const rect = conv->visualRect(index);
            auto const point = conv->viewport()->mapToGlobal(rect.topLeft());
            out["conversation"] = QJsonArray{point.x(), point.y(), rect.width(), rect.height()};
        }
    }
    else if (op == "reading")
    {
        auto* unread = button("historyDownButton");
        auto* list = window.findChild<QListView*>("messageList");
        if (cmd["activate"].toBool())
        {
            window.activateWindow();
        }
        if (auto id = cmd["through"].toInteger())
        {
            list->scrollTo(chat->messages_->message_index(id), QAbstractItemView::PositionAtBottom);
        }
        if (auto id = cmd["jumpReply"].toInteger())
        {
            chat->reading_->jump_to(id);
        }
        if (auto id = cmd["loadAround"].toInteger())
        {
            chat->reading_->request_position({id, std::nullopt});
        }
        if (cmd["requestOlder"].toBool())
        {
            chat->reading_->request_older();
        }
        if (cmd["requestNewer"].toBool())
        {
            chat->reading_->request_newer();
        }
        auto kInspect = chat->messages_->message_index(cmd["inspect"].toInteger());
        if (const auto name = cmd["pendingAt"].toString(); !name.isEmpty())
        {
            for (int row = 0; row < model->rowCount(); ++row)
            {
                auto ix = model->index(row, 0);
                if (!ix.data(message_model::kIdRole).toLongLong() && ix.data(message_model::kTextRole).toString().startsWith(name))
                {
                    kInspect = ix;
                    break;
                }
            }
        }
        if (kInspect.isValid() && cmd.contains("atY"))
        {
            auto* scroll = list->verticalScrollBar();
            scroll->setValue(scroll->value() + list->visualRect(kInspect).top() - cmd["atY"].toInt());
        }
        out["inspectTop"] = list->visualRect(kInspect).top();
        out["buttonText"] = unread->text();
        if (cmd["up"].toBool())
        {
            auto* scroll = list->verticalScrollBar();
            scroll->setValue(scroll->maximum() / 2);
        }
        if (cmd["older"].toBool())
        {
            list->verticalScrollBar()->setValue(0);
        }
        if (cmd["bottom"].toBool())
        {
            list->scrollToBottom();
        }
        if (cmd["latest"].toBool())
        {
            QKeyEvent end(QEvent::KeyPress, Qt::Key_End, Qt::NoModifier);
            QApplication::sendEvent(list, &end);
        }
        if (cmd["unread"].toBool() && unread->isVisible())
        {
            QTimer::singleShot(0, unread, &QPushButton::click);
        }
        out["unread"] = unread->isVisible();
        out["boundary"] = chat->messages_->unread_boundary();
        auto top = list->indexAt(QPoint(1, 0));
        out["topId"] = top.data(message_model::kIdRole).toLongLong();
        out["offset"] = list->visualRect(top).top();
        out["topClient"] = top.data(message_model::kClientIdRole).toLongLong();
        out["topText"] = top.data(message_model::kTextRole).toString().left(40);
        out["topFailed"] = top.data(message_model::kSendStateRole).toInt() == message_model::kFailed;
        out["tailLoaded"] = chat->reading_->tail_loaded();
        out["oldestLoaded"] = chat->reading_->exhausted();
        out["count"] = static_cast<qint64>(chat->reading_->unread());
        for (int row = 0; row < conv->model()->rowCount(); ++row)
        {
            auto ix = conv->model()->index(row, 0);
            if (ix.data(conversation_model::kFolderHeaderRole).toBool())
            {
                auto folders = out["folderCounts"].toObject();
                folders[ix.data().toString()] = ix.data(conversation_model::kUnreadRole).toLongLong();
                out["folderCounts"] = folders;
            }
        }
        auto marker = chat->messages_->message_index(chat->messages_->unread_boundary());
        out["boundaryTop"] = list->visualRect(marker).top();
        out["height"] = list->viewport()->height();
        if (auto context = cmd["context"].toInteger())
        {
            QTimer::singleShot(0, chat, [chat, context] { emit chat->message_context_requested(chat->active_conversation(), context); });
        }
        out["latest"] = !chat->reading_->tail_loaded() || list->verticalScrollBar()->value() != list->verticalScrollBar()->maximum();
        out["ready"] = chat->reading_->ready();
        out["viewingLatest"] = chat->reading_->viewing_latest();
        out["active"] = window.isActiveWindow();
        out["popup"] = QApplication::activePopupWidget() != nullptr;
        out["scroll"] = list->verticalScrollBar()->value();
        out["maximum"] = list->verticalScrollBar()->maximum();
        out["last"] = chat->latest_message_id();
        out["first"] = chat->messages_->first_message_id();
        out["read"] = chat->messages_->read_position(chat->self_user());
        out["status"] = chat->message_status_->text();
    }
    else if (op == "receipts")
    {
        if (cmd.contains("trace"))
        {
            controls.trace_receipts = cmd["trace"].toBool();
            controls.receipt_changes = {};
        }
        if (auto user = cmd["reader"].toInteger())
        {
            chat->set_read_message(chat->active_conversation(), user, cmd["through"].toInteger());
        }
        if (auto peer = cmd["peer"].toInteger())
        {
            out["watermark"] = chat->messages_->read_position(peer);
        }
        if (cmd["refreshMembers"].toBool())
        {
            window.client_->get_members(chat->active_conversation());
        }
        if (auto id = cmd["show"].toInteger())
        {
            auto const target = chat->messages_->message_index(id);
            view->scrollTo(target);
            const auto point = view->visualRect(target).center();
            QTimer::singleShot(0, view, [view, point] { choose_menu_action(view, point, QStringLiteral("已读成员")); });
        }
        if (auto* dialog = window.findChild<QDialog*>("readDetailsDialog"))
        {
            auto const* list = dialog->findChild<QListWidget*>("readMembersList");
            QJsonArray readers;
            for (int row = 0; row < list->count(); ++row)
            {
                readers.append(list->item(row)->data(Qt::UserRole).toLongLong());
            }
            out["dialogReaders"] = readers;
            if (cmd["close"].toBool())
            {
                dialog->reject();
            }
        }
        QJsonArray rows;
        for (auto const& value : cmd["messages"].toArray())
        {
            auto const id = value.toInteger();
            auto const row = chat->messages_->message_index(id);
            QJsonArray readers;
            for (auto const& member : chat->messages_->read_members(id))
            {
                readers.append(member.id);
            }
            rows.append(QJsonObject{{"shown", row.isValid()}, {"read", row.data(message_model::kReadRole).toBool()}, {"readers", readers}});
        }
        out["rows"] = rows;
        out["changes"] = controls.receipt_changes;
    }
    else if (op == "soak_state")
    {
        out["user"] = chat->self_user();
        out["conversation"] = chat->active_conversation();
        out["floor"] = chat->history_floor(chat->active_conversation());
        out["first"] = chat->messages_->first_message_id();
        out["last"] = chat->messages_->last_message_id();
        out["visit"] = qint64(chat->conversation_visit_);
        out["connection"] = qint64(window.client_->connection_generation_.load());
        out["history"] = qint64(window.client_->messages_generation_);
        out["connected"] = chat->connection_available_ && !window.reconnect_->active();
        out["ready"] = chat->reading_->ready();
        out["tail"] = chat->reading_->tail_loaded();
        if (cmd["metadataOnly"].toBool())
        {
            return out;
        }
        QJsonArray rows;
        auto append = [&rows](message_data const& m, int state)
        {
            auto const text = m.text.toUtf8();
            QJsonObject row{{"id", m.id},
                            {"conversation", m.conversation},
                            {"client_id", m.client_id},
                            {"sender", m.from},
                            {"bytes", text.size()},
                            {"sha256", QString::fromLatin1(QCryptographicHash::hash(text, QCryptographicHash::Sha256).toHex())},
                            {"edited_at", m.edited_at},
                            {"deleted", m.deleted},
                            {"markdown", m.markdown},
                            {"reply", m.reply.id},
                            {"forwarded_user", m.forwarded_user},
                            {"content", m.content},
                            {"send_state", state}};
            if (m.attachment)
            {
                row["attachment"] = QJsonObject{{"name", m.attachment->filename}, {"size", m.attachment->size}, {"type", m.attachment->media_type}};
            }
            rows.append(row);
        };
        for (auto const& message : chat->messages_->messages_)
        {
            append(message, message_model::kSent);
        }
        for (auto const& pending : chat->messages_->pending_)
        {
            append(pending.message, pending.failed ? message_model::kFailed : pending.waiting ? message_model::kWaiting : message_model::kSending);
        }
        out["rows"] = rows;
    }
    else if (op == "state")
    {
        out["user"] = chat->self_user();
        out["conv"] = chat->active_conversation();
        out["floor"] = chat->history_floor(chat->active_conversation());
        out["enabled"] = edit->isEnabled();
        out["sendEnabled"] = button("sendButton")->isEnabled();
        out["emojiEnabled"] = button("emojiButton")->isEnabled();
        auto const* notice = window.findChild<QLabel*>("groupSpeechNotice");
        out["speech"] = notice->isVisible() ? notice->text() : QString{};
        out["notice"] = window.findChild<QLabel*>("toastText")->text();
        out["draft"] = edit->toPlainText();
        out["markdown"] = button("markdownButton")->isChecked();
        out["reply"] = button("cancelReplyButton")->isVisible();
        out["preview"] = window.findChild<QLabel*>("replyPreview")->text();
        QJsonArray rows;
        for (int i = 0; i < model->rowCount(); ++i)
        {
            auto idx = model->index(i, 0);
            const auto id = idx.data(message_model::kIdRole).toLongLong();
            if (cmd["pendingOnly"].toBool() && id)
            {
                continue;
            }
            QJsonObject row{{"text", idx.data(message_model::kTextRole).toString()}, {"id", id}};
            if (cmd["polls"].toBool())
            {
                auto poll = idx.data(message_model::kPollRole);
                QJsonArray counts;
                for (auto const& choice : poll.value<chat::poll_summary>().options)
                {
                    counts.append(QJsonObject{{"label", QString::fromStdString(choice.label)}, {"votes", qint64(choice.votes)}});
                }
                row["poll"] = counts;
                row["pollClosed"] = poll.isValid() && poll.value<chat::poll_summary>().closed;
            }
            if (cmd["reactions"].toBool())
            {
                row["reactionGroups"] = idx.data(message_model::kReactionsRole).value<QList<reaction_data>>().size();
            }
            if (cmd["authors"].toBool())
            {
                row["author"] = idx.data(message_model::kSenderNameRole).toString();
                row["forward"] = idx.data(message_model::kForwardedFromRole).toString();
                row["quote"] = idx.data(message_model::kReplyTextRole).toString();
            }
            rows.append(row);
        }
        out["rows"] = rows;
    }
    return out;
}
}

int main(int argc, char** argv)
{
    if (!qEnvironmentVariableIsSet("CHAT_TEST_NATIVE_DESKTOP") || qEnvironmentVariableIsSet("CHAT_TEST_WIDGET_FILE_DIALOGS"))
    {
        QApplication::setAttribute(Qt::AA_DontUseNativeDialogs);
    }
    QApplication app(argc, argv);
    if (argc != 2)
    {
        return 2;
    }
    QApplication::setOrganizationName("chat");
    QApplication::setApplicationName("chat_qt");
    theme_manager::instance().load_settings();
    if (!theme_manager::instance().valid())
    {
        return 2;
    }
    main_window window(QString::fromUtf8(argv[1]));
    window.show();
    auto* chat = window.findChild<chat_widget*>();
    auto* bridge = window.client_.get();
    probe_controls controls;
    QObject::connect(
        chat->messages_,
        &QAbstractItemModel::dataChanged,
        &window,
        [&](auto const& first, auto const& last, auto const& roles)
        {
            if (controls.trace_receipts && roles.contains(message_model::kReadRole))
            {
                controls.receipt_changes.append(QJsonArray{
                    first.data(message_model::kIdRole).toLongLong(), last.data(message_model::kIdRole).toLongLong(), last.row() - first.row() + 1});
            }
        });
    auto observe = [&](auto signal, QString key)
    { QObject::connect(bridge, signal, &window, [&, key] { controls.deliveries[key] = controls.deliveries.value(key).toInt() + 1; }); };
    observe(&client_bridge::poll_changed, "update");
    observe(&client_bridge::poll_received, "poll");
    observe(&client_bridge::voters_received, "voters");
    observe(&client_bridge::bundle_received, "bundle");
    observe(&client_bridge::bundle_image_received, "image");
    observe(&client_bridge::notifications_changed, "preference");
    observe(&client_bridge::message_updated, "edit");
    observe(&client_bridge::members_received, "members");
    observe(&client_bridge::reaction_changed, "reaction");
    observe(&client_bridge::messages_received, "history");
    observe(&client_bridge::message_received, "new");
    observe(&client_bridge::global_search_received, "globalSearch");
    observe(&client_bridge::users_received, "userSearch");
    QObject::connect(bridge,
                     &client_bridge::send_finished,
                     &window,
                     [&](qint64 conversation, qint64 client_id, message_data const& message)
                     {
                         if (!message.attachment || message.deleted || !message.id || message.from != chat->self_user())
                         {
                             return;
                         }
                         auto receipt = controls.attachment_receipts.find(message.attachment->filename);
                         if (receipt != controls.attachment_receipts.end() && receipt->value("conversation").toInteger() == conversation)
                         {
                             receipt->insert("id", message.id);
                             receipt->insert("client_id", client_id);
                         }
                     });
    auto* downloads = &bridge->downloads();
    QObject::disconnect(bridge, &client_bridge::text_saved, chat->composer_, &message_composer::finish_text_save);
    QObject::connect(bridge,
                     &client_bridge::text_saved,
                     chat,
                     [&](qint64 id, QString const& error)
                     {
                         controls.text_save.receive(
                             [chat](qint64 task, QString result) { chat->composer_->finish_text_save(task, std::move(result)); }, id, error);
                     });
    QObject::disconnect(bridge, &client_bridge::download_finished, downloads, &download_tasks::finish);
    QObject::connect(
        bridge,
        &client_bridge::download_finished,
        downloads,
        [&](qint64 id, quint64 attempt, QString const& error)
        {
            controls.download.receive(
                [downloads](qint64 task, quint64 run, QString const& result) { downloads->finish(task, run, result); }, id, attempt, error);
        });
    QSocketNotifier input(0, QSocketNotifier::Read);
    QObject::connect(&input,
                     &QSocketNotifier::activated,
                     &app,
                     [&]
                     {
                         std::string line;
                         if (!std::getline(std::cin, line))
                         {
                             app.quit();
                             return;
                         }
                         auto cmd = QJsonDocument::fromJson(QByteArray::fromStdString(line)).object();
                         auto out = dispatch(window, controls, cmd);
                         std::cout << QJsonDocument(out).toJson(QJsonDocument::Compact).constData() << std::endl;
                     });
    return app.exec();
}
