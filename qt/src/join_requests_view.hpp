#ifndef CHAT_QT_SRC_JOIN_REQUESTS_VIEW_HPP
#define CHAT_QT_SRC_JOIN_REQUESTS_VIEW_HPP

#include <QHash>
#include <QList>
#include <QScrollArea>

#include <memory>
#include <vector>

#include "pending_request.hpp"

class QLabel;
class QVBoxLayout;
class avatar_cache;
class empty_state;
class request_row;

class join_requests_view final : public QScrollArea
{
    Q_OBJECT

   public:
    struct group
    {
        qint64 id = 0;
        QString title;
    };

    join_requests_view(avatar_cache& avatars, bool titled, QWidget* parent);

    void set_groups(QList<group> const& groups);
    void begin_loading(qint64 conversation);
    void set_requests(qint64 conversation, QList<pending_request> const& requests, qint64 next, bool older);
    void set_error(qint64 conversation, QString const& message);
    void finish_response(qint64 conversation, qint64 user, bool accept, bool succeeded);
    void set_connection_available(bool available);
    qint64 pending_count(qint64 conversation) const;
    bool has_group(qint64 conversation) const;

   signals:
    void response_requested(qint64 conversation, qint64 user, bool accept);
    void user_requested(qint64 user, QString username);
    void more_requested(qint64 conversation, qint64 before);

   private:
    struct section
    {
        qint64 id = 0;
        QWidget* box = nullptr;
        QLabel* heading = nullptr;
        QVBoxLayout* rows = nullptr;
        QHash<qint64, request_row*> by_user;
        qint64 next = 0;
        bool loading = false;
        bool loading_more = false;
        QString error;
    };

    section* find(qint64 conversation);
    section const* find(qint64 conversation) const;
    request_row* row_for(section& part, pending_request const& request);
    void drop(section& part, request_row* row);
    void update_state();
    void load_more_if_needed();

    avatar_cache& avatars_;
    bool titled_;
    bool available_ = true;
    QVBoxLayout* sections_ = nullptr;
    std::vector<std::unique_ptr<section>> parts_;
    empty_state* empty_ = nullptr;
};

#endif
