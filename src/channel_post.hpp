#ifndef CHAT_SRC_CHANNEL_POST_HPP
#define CHAT_SRC_CHANNEL_POST_HPP

#include <boost/http/server/route_handler.hpp>
#include <boost/capy/task.hpp>

class database;
class online_users;
class s3_objects;

boost::capy::task<void> handle_publish_request(boost::http::route_params& request, database& db, online_users& users, s3_objects& objects);

#endif
