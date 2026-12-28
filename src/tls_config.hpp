#ifndef CHAT_SRC_TLS_CONFIG_HPP
#define CHAT_SRC_TLS_CONFIG_HPP

#include <expected>
#include <string>
#include <string_view>

#include <boost/corosio/tls_context.hpp>

std::expected<boost::corosio::tls_context, std::string> make_server_tls_context(std::string_view certificate_chain_file,
                                                                                std::string_view private_key_file);

#endif
