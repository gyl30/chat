import argparse

from chat_bot import Bot


def reply(bot, offset, scope):
    updates = bot.receive(offset=offset, scope=scope, timeout=25)["updates"]
    if not updates:
        return offset
    item = updates[0]
    message = item["message"]
    conversation = message["conversation"] if scope else None
    receipt = bot.send("已收到", reply_to=message["id"], conversation=conversation,
                       key=f"example-reply-{item['update_id']}")
    bot.edit(receipt["message_id"], "处理完成", conversation=conversation)
    return item["update_id"] + 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="回复一条消息，打印下次接收的 offset")
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--all", action="store_true", help="同时处理授权群组和附件")
    args = parser.parse_args()
    print(reply(Bot.from_env(), args.offset, "all" if args.all else None))
