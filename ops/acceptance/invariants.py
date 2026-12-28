import asyncio
import random
import sys

from fixture import fixture

USERS = (1, 2, 3)


class Model:
    def __init__(self):
        self.messages = {}
        self.member = {1: True, 2: True, 3: True}
        self.joined = {1: 0, 2: 0, 3: 0}
        self.cleared = {1: 0, 2: 0, 3: 0}
        self.read_floor = {1: 0, 2: 0, 3: 0}
        self.polls = {}

    def floor(self, user):
        return max(self.joined[user], self.cleared[user])

    def visible(self, user, message):
        return self.member[user] and message > self.floor(user)

    def latest(self):
        return max(self.messages, default=0)

    def unread(self, user, read):
        floor = max(read, self.floor(user))
        return sum(
            1
            for i, m in self.messages.items()
            if i > floor and not m["deleted"] and m["sender"] != user
        )


def bits(value):
    return bin(value).count("1")


class Run:
    def __init__(self, seed, clients, group):
        self.rng = random.Random(seed)
        self.clients = clients
        self.group = group
        self.model = Model()
        self.trace = []
        self.next_client_id = 1000

    def fail(self, message):
        tail = "\n".join(self.trace[-80:])
        raise AssertionError(f"{message}\n最近操作：\n{tail}")

    def expect(self, condition, message):
        if not condition:
            self.fail(message)

    async def send(self, user, poll=False):
        self.next_client_id += 1
        client_id = self.next_client_id
        params: dict = dict(conversation=self.group, text=f"m{client_id}", client_id=client_id)
        count = self.rng.randint(2, 4)
        multiple = self.rng.random() < 0.5
        if poll:
            params["poll_options"] = [f"o{i}" for i in range(count)]
            params["poll_settings"] = dict(anonymous=False, multiple=multiple, correct=0, explanation="")
        response = await self.clients[user].ask("send_message", **params)
        self.trace.append(f"{user} send poll={poll} -> {response.get('result', {}).get('id')} {response.get('error')}")
        allowed = self.model.member[user]
        self.expect(("error" not in response) == allowed, f"发送结果与成员身份不符：user={user}")
        if not allowed:
            return
        message = response["result"]["id"]
        self.expect(message > self.model.latest(), "新消息编号没有单调递增")
        self.model.messages[message] = dict(sender=user, text=params["text"], deleted=False, poll=poll)
        if poll:
            self.model.polls[message] = dict(
                count=count,
                multiple=multiple,
                votes={},
                closed=False,
                revision=1,
            )
        replay = await self.clients[user].ask("send_message", **params)
        self.expect(replay.get("result", {}).get("id") == message, "相同 client_id 重发没有返回原消息")
        self.expect(self.model.latest() == message, "重发产生了新消息")

    def pick_message(self):
        if not self.model.messages:
            return None
        return self.rng.choice(sorted(self.model.messages))

    async def edit(self, user):
        message = self.pick_message()
        if message is None:
            return
        m = self.model.messages[message]
        response = await self.clients[user].ask(
            "edit_message", conversation=self.group, message=message, text=f"e{message}-{user}"
        )
        self.trace.append(f"{user} edit {message} -> {response.get('error')}")
        allowed = m["sender"] == user and self.model.visible(user, message) and not m["deleted"] and not m["poll"]
        self.expect(("error" not in response) == allowed, f"编辑权限不符：user={user} message={message} {m}")
        if allowed:
            m["text"] = f"e{message}-{user}"

    async def delete(self, user):
        message = self.pick_message()
        if message is None:
            return
        m = self.model.messages[message]
        response = await self.clients[user].ask("delete_message", conversation=self.group, message=message)
        self.trace.append(f"{user} delete {message} -> {response.get('error')}")
        allowed = m["sender"] == user and self.model.visible(user, message)
        self.expect(("error" not in response) == allowed, f"撤回权限不符：user={user} message={message} {m}")
        if allowed:
            m["deleted"] = True

    async def mark_read(self, user):
        message = self.pick_message()
        if message is None or not self.model.visible(user, message):
            return
        response = await self.clients[user].ask("mark_read", conversation=self.group, message=message)
        self.trace.append(f"{user} mark_read {message} -> {response.get('error')}")
        self.expect("error" not in response, f"可见消息标记已读失败：{response}")
        self.model.read_floor[user] = max(self.model.read_floor[user], message)

    async def clear(self, user):
        message = self.pick_message()
        if message is None or not self.model.member[user]:
            return
        response = await self.clients[user].ask("clear_history", conversation=self.group, through=message)
        self.trace.append(f"{user} clear {message} -> {response.get('error')}")
        if "error" not in response:
            self.model.cleared[user] = max(self.model.cleared[user], message)

    async def leave(self, user):
        if user == 1 or not self.model.member[user]:
            return
        response = await self.clients[user].ask("leave_group", conversation=self.group)
        self.trace.append(f"{user} leave -> {response.get('error')}")
        self.expect("error" not in response, f"成员退群失败：{response}")
        self.model.member[user] = False

    async def rejoin(self, user):
        if self.model.member[user]:
            return
        response = await self.clients[1].ask("invite_group_members", conversation=self.group, members=[user])
        self.trace.append(f"1 invite {user} -> {response.get('error')}")
        self.expect("error" not in response, f"群主重新邀请失败：{response}")
        self.model.member[user] = True
        self.model.joined[user] = self.model.latest()
        self.model.cleared[user] = 0
        self.model.read_floor[user] = 0

    async def vote(self, user):
        if not self.model.polls:
            return
        message = self.rng.choice(sorted(self.model.polls))
        poll = self.model.polls[message]
        choices = self.rng.randrange(0, 1 << (poll["count"] + 1))
        response = await self.clients[user].ask(
            "vote_poll", conversation=self.group, message=message, choices=choices
        )
        self.trace.append(f"{user} vote {message} {choices:b} -> {response.get('error')}")
        allowed = (
            self.model.visible(user, message)
            and not self.model.messages[message]["deleted"]
            and not poll["closed"]
            and choices < (1 << poll["count"])
            and (poll["multiple"] or bits(choices) <= 1)
        )
        self.expect(("error" not in response) == allowed, f"投票结果与规则不符：user={user} poll={poll} choices={choices:b}")
        if allowed and poll["votes"].get(user, 0) != choices:
            if choices:
                poll["votes"][user] = choices
            else:
                poll["votes"].pop(user, None)
            poll["revision"] += 1

    async def close(self, user):
        if not self.model.polls:
            return
        message = self.rng.choice(sorted(self.model.polls))
        poll = self.model.polls[message]
        response = await self.clients[user].ask("close_poll", conversation=self.group, message=message)
        self.trace.append(f"{user} close {message} -> {response.get('error')}")
        sender = self.model.messages[message]["sender"]
        allowed = (
            self.model.visible(user, message)
            and not self.model.messages[message]["deleted"]
            and (user == sender or user == 1)
        )
        self.expect(("error" not in response) == allowed, f"结束投票权限不符：user={user} sender={sender}")
        if allowed and not poll["closed"]:
            poll["closed"] = True
            poll["revision"] += 1

    async def history(self, user):
        seen = {}
        before = None
        visible_after = None
        while True:
            params = dict(conversation=self.group)
            if before is not None:
                params["before"] = before
            page = await self.clients[user].ok("get_messages", **params)
            visible_after = page["visible_after"]
            for m in page["messages"]:
                seen[m["id"]] = m
            if not page["has_more"] or not page["messages"]:
                return seen, visible_after
            before = min(m["id"] for m in page["messages"])

    async def check(self):
        for user in USERS:
            client = self.clients[user]
            if not self.model.member[user]:
                response = await client.ask("get_messages", conversation=self.group)
                self.expect("error" in response, f"非成员仍能读取群消息：user={user}")
                continue
            seen, visible_after = await self.history(user)
            assert visible_after is not None
            self.expect(visible_after == self.model.floor(user), f"可见下界不符：user={user} 服务端={visible_after} 模型={self.model.floor(user)}")
            expected = {i for i in self.model.messages if i > self.model.floor(user)}
            self.expect(set(seen) == expected, f"历史集合不符：user={user} 多出={sorted(set(seen) - expected)} 缺少={sorted(expected - set(seen))}")
            for i, m in seen.items():
                model = self.model.messages[i]
                self.expect(m["deleted"] == model["deleted"], f"撤回状态不符：message={i}")
                if not model["deleted"]:
                    self.expect(m["text"] == model["text"], f"正文不符：message={i} 服务端={m['text']!r} 模型={model['text']!r}")
            listing = await client.ok("get_conversations")
            room = next((c for c in listing["conversations"] if c["id"] == self.group), None)
            self.expect(room is not None, f"成员的会话列表缺少群：user={user}")
            assert room is not None
            candidates = [
                read
                for read in [self.model.read_floor[user], *sorted(self.model.messages)]
                if read >= self.model.read_floor[user] and self.model.unread(user, read) == room["unread"]
            ]
            self.expect(candidates, f"未读数无法由不回退的已读位置解释：user={user} unread={room['unread']} 已读下界={self.model.read_floor[user]}")
            self.model.read_floor[user] = candidates[0]
            for message, poll in self.model.polls.items():
                if not self.model.visible(user, message) or self.model.messages[message]["deleted"]:
                    continue
                state = await client.ok("get_poll", conversation=self.group, message=message)
                summary = state["summary"]
                tally = [sum(1 for v in poll["votes"].values() if v & (1 << i)) for i in range(poll["count"])]
                if not poll["votes"].get(user) and not poll["closed"]:
                    tally = [0] * poll["count"]
                self.expect([o["votes"] for o in summary["options"]] == tally, f"票数不符：poll={message} 服务端={summary['options']} 模型={tally}")
                self.expect(summary["participants"] == len(poll["votes"]), f"参与人数不符：poll={message}")
                self.expect(summary["closed"] == poll["closed"], f"结束状态不符：poll={message}")
                self.expect(summary["revision"] == poll["revision"], f"投票版本不符：poll={message} 服务端={summary['revision']} 模型={poll['revision']}")
                self.expect(summary["selection"] == poll["votes"].get(user, 0), f"本人选择不符：poll={message} user={user}")

    async def step(self):
        user = self.rng.choice(USERS)
        operations = [
            (self.send, 6),
            (lambda u: self.send(u, poll=True), 1),
            (self.edit, 2),
            (self.delete, 2),
            (self.mark_read, 3),
            (self.clear, 1),
            (self.leave, 1),
            (self.rejoin, 2),
            (self.vote, 4),
            (self.close, 1),
        ]
        operation = self.rng.choices([o for o, _ in operations], [w for _, w in operations])[0]
        await operation(user)
        await self.check()


async def main(seeds, steps):
    for seed in seeds:
        async with fixture() as (_, login, a, b, _direct, _pid):
            c = await login("c", "c", True)
            await a.ok("send_friend_request", user=3)
            await c.ok("respond_friend_request", user=1, accept=True)
            group = (await a.ok("create_group", title="不变量", members=[2, 3]))["conversation"]
            run = Run(seed, {1: a, 2: b, 3: c}, group)
            await run.check()
            for _ in range(steps):
                await run.step()
        print(f"PASS invariants seed={seed} steps={steps}")


if __name__ == "__main__":
    first = int(sys.argv[1]) if len(sys.argv) > 1 else 1
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 5
    steps = int(sys.argv[3]) if len(sys.argv) > 3 else 120
    asyncio.run(main(range(first, first + count), steps))
