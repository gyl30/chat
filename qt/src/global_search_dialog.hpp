#ifndef CHAT_QT_SRC_GLOBAL_SEARCH_DIALOG_HPP
#define CHAT_QT_SRC_GLOBAL_SEARCH_DIALOG_HPP

#include <QDialog>
#include <QHash>
#include <utility>

#include "message_data.hpp"

namespace chat
{
struct message_search_page;
}
class chat_widget;
class client_bridge;
class QLineEdit;
class QListWidget;
class QListWidgetItem;
class QPushButton;
class QLabel;
class empty_state;
class QCheckBox;
class QComboBox;
class QDateEdit;

class global_search_dialog final : public QDialog
{
   public:
    global_search_dialog(client_bridge& client,
                         chat_widget& chat,
                         QWidget* parent,
                         QString const& self_name = {},
                         bool mentions_me = false,
                         QString const& query = {},
                         bool submit_query = false);
    std::pair<qint64, qint64> chosen() const { return chosen_; }

   private:
    void search(qint64 before);
    chat::message_search_filter search_filter() const;
    void set_status(QString message = {}, bool empty_result = false);
    void filter_changed();
    void set_filter_error(QString const& text);
    void choose(QListWidgetItem* item);
    void show_results();
    void show_empty_result();
    void set_page(quint64 request, chat::message_search_page const& page, QString const& error);
    void insert_hit(chat::message_search_hit const& hit, QString snippet);
    void discard(qint64 conversation, qint64 through);
    void remove_scope(qint64 conversation);
    void updated(qint64 conversation, message_data const& message, QString const& error);

    client_bridge& client_;
    chat_widget& chat_;
    qint64 const self_;
    QLineEdit* query_;
    QPushButton* submit_;
    QPushButton* toggle_filters_;
    QComboBox* period_;
    QWidget* filters_;
    QComboBox* conversation_;
    QComboBox* category_;
    QComboBox* sender_;
    QDateEdit* start_date_;
    QDateEdit* end_date_;
    QCheckBox* start_enabled_;
    QCheckBox* end_enabled_;
    QCheckBox* mentions_me_;
    chat::message_search_filter submitted_filter_;
    quint64 scope_request_ = 0;
    quint64 sender_request_ = 0;
    bool submitted_ = false;
    QListWidget* results_;
    QPushButton* more_;
    QLabel* status_;
    QLabel* filter_error_;
    empty_state* empty_;
    QHash<qint64, QString> page_edits_;
    QHash<qint64, qint64> page_floors_;
    QHash<quint64, QPair<qint64, qint64>> mention_checks_;
    quint64 request_ = 0;
    qint64 next_before_ = 0;
    std::pair<qint64, qint64> chosen_{};
};

#endif
