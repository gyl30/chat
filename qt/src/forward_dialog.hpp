#ifndef CHAT_QT_SRC_FORWARD_DIALOG_HPP
#define CHAT_QT_SRC_FORWARD_DIALOG_HPP

#include <QDialog>
#include <QList>
#include <QPersistentModelIndex>
#include <functional>
#include <optional>

#include "presence_data.hpp"

class avatar_cache;
class contacts_panel;
class conversation_model;
class empty_state;
class message_model;
class QDialogButtonBox;
class QLabel;
class QLineEdit;
class QListWidget;
class QPushButton;

struct forward_choice
{
    qint64 conversation = 0;
    qint64 peer = 0;
    bool merged = false;
    QList<qint64> messages;
};

class forward_dialog final : public QDialog
{
    Q_OBJECT

   public:
    struct sources
    {
        conversation_model& conversations;
        contacts_panel& contacts;
        message_model& messages;
        avatar_cache& avatars;
        std::function<std::optional<presence_data>(qint64)> presence;
        std::function<bool()> available;
    };

    forward_dialog(sources const& sources, QList<QPersistentModelIndex> rows, QWidget* parent);

    std::optional<forward_choice> choice() const;

   private:
    void build_form();
    void add_mode_buttons(QWidget* form);
    void connect_sources();
    QList<qint64> source_ids() const;
    bool merged() const;
    void refresh();
    void populate();
    void add_target(qint64 id,
                    qint64 peer,
                    QString const& name,
                    QString const& username,
                    QString const& nickname,
                    qint64 avatar,
                    QString const& query,
                    qint64 previous,
                    qint64 previous_peer);

    sources sources_;
    QList<QPersistentModelIndex> rows_;
    QLineEdit* search_ = nullptr;
    QListWidget* targets_ = nullptr;
    empty_state* empty_ = nullptr;
    QLabel* preview_ = nullptr;
    QWidget* modes_bar_ = nullptr;
    QPushButton* bundle_ = nullptr;
    QPushButton* send_ = nullptr;
};

#endif
