#ifndef CHAT_QT_SRC_GROUPS_PANEL_HPP
#define CHAT_QT_SRC_GROUPS_PANEL_HPP

#include <optional>

#include <QObject>
#include <QString>

#include "conversation_data.hpp"

class QLineEdit;
class QListWidget;
class QListWidgetItem;
class QMenu;
class QPoint;
class QPushButton;
class QStackedWidget;
class QWidget;
class avatar_cache;
class conversation_model;
class empty_state;
class sidebar_page_bar;

class groups_panel final : public QObject
{
    Q_OBJECT

   public:
    groups_panel(QWidget& host, QStackedWidget& sidebar, avatar_cache& avatars, conversation_model const& rooms);

    void show();
    void close();
    void set_connection_available(bool available);
    void refresh_theme();

   signals:
    void conversation_requested(conversation_data conversation);
    void members_requested(qint64 conversation, QString title, bool requests);
    void create_requested();
    void join_requested();

   private:
    QPushButton* make_entry(QString const& text, QString const& name);
    void refresh();
    void fill_applications();
    void open(QListWidgetItem* row);
    void row_menu(QPoint point);
    std::optional<conversation_data> find_room(qint64 id) const;

    QStackedWidget& sidebar_;
    avatar_cache& avatars_;
    conversation_model const& rooms_;

    QWidget* page_ = nullptr;
    sidebar_page_bar* bar_ = nullptr;
    QLineEdit* search_ = nullptr;
    QPushButton* create_button_ = nullptr;
    QPushButton* join_button_ = nullptr;
    QPushButton* applications_button_ = nullptr;
    QMenu* applications_ = nullptr;
    QListWidget* list_ = nullptr;
    empty_state* empty_ = nullptr;
};

#endif
