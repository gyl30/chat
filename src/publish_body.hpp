#ifndef CHAT_SRC_PUBLISH_BODY_HPP
#define CHAT_SRC_PUBLISH_BODY_HPP

#include <cstdio>
#include <memory>
#include <boost/http/server/route_handler.hpp>
#include "publish_store.hpp"

using post_file = std::unique_ptr<std::FILE, decltype(&std::fclose)>;
boost::capy::task<int> read_post_body(boost::http::route_params& request, channel_post& post, post_file& file);
#endif
