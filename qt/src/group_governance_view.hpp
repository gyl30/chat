#ifndef CHAT_QT_SRC_GROUP_GOVERNANCE_VIEW_HPP
#define CHAT_QT_SRC_GROUP_GOVERNANCE_VIEW_HPP

#include <chat/conversation.hpp>
#include <QScrollArea>

class client_bridge;

class group_governance_view final : public QScrollArea
{
  public:
    group_governance_view(client_bridge& client, qint64 group, QWidget* parent);
    void refresh(qint64 before = 0);

  private:
    void submit(chat::group_management request);
    void render(chat::group_governance const& data, QString const& error);
    client_bridge& client_;
    qint64 group_;
    bool pending_ = false;
    int hours_ = 24;
    int uses_ = 1;
};

#endif
