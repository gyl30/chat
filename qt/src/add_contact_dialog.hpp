#ifndef CHAT_QT_SRC_ADD_CONTACT_DIALOG_HPP
#define CHAT_QT_SRC_ADD_CONTACT_DIALOG_HPP

#include <QDialog>
#include <functional>

#include "user_data.hpp"

class avatar_cache;
class dialog_intro;
class QTimer;
class QLineEdit;
class QListView;
class user_model;

class add_contact_dialog final : public QDialog
{
    Q_OBJECT

   public:
    add_contact_dialog(QWidget* host, avatar_cache& avatars, std::function<QString(qint64)> relation_note);
    void open_under(QWidget* parent);
    void reset();
    void set_connection_available(bool available);
    void refresh_notes();
    void show_results(QList<user_data> users, quint64 request);
    void show_error(QString message, quint64 request);

   signals:
    void search_requested(QString query, quint64 request);
    void user_details_requested(qint64 user, QString username);

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    void search();
    void select(QModelIndex const& index);
    void clear_results();
    void set_status(QString message = {}, QString hint = {}, bool error = false);

    QLineEdit* search_;
    dialog_intro* intro_;
    QTimer* debounce_;
    user_model* users_;
    QListView* view_;
    QString query_;
    quint64 request_ = 0;
    bool connection_available_ = true;
};

#endif
