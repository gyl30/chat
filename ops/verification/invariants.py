from z3 import And, Bool, If, Implies, Ints, Not, Or, Solver, sat, unsat

MAX = 2**63 - 1


def prove(name, assumptions, claim):
    solver = Solver()
    solver.add(assumptions)
    if solver.check() != sat:
        raise AssertionError(f"{name} 的前提不可满足或未知")
    solver.add(Not(claim))
    result = solver.check()
    if result != unsat:
        raise AssertionError((name, result, solver.model() if result == sat else solver.reason_unknown()))
    print("PROVED", name)


def pagination():
    mid, before, split, visible = Ints("mid before split visible")
    first = Bool("first")
    bounds = And(1 <= mid, mid <= MAX, 1 <= before, before <= MAX)
    upper = If(first, MAX, before - 1)
    eligible = Or(first, mid < before)
    old = Solver()
    old.add(bounds, first, eligible, Not(mid < If(first, MAX, before)))
    if old.check() != sat or old.model()[mid].as_long() != MAX:
        raise AssertionError("未复现旧版最大编号反例")
    print("COUNTEREXAMPLE 旧版首页漏掉编号", old.model()[mid])
    prove("倒序上界包含首页最大值且排除显式游标", bounds, (mid <= upper) == eligible)
    newer = And(mid > split, mid <= upper, mid > visible)
    older = And(mid <= split, mid > visible)
    prove("新旧搜索区间不重叠，合并后不遗漏可见编号",
          And(bounds, split >= 0, split <= upper, visible >= 0),
          And(Not(And(newer, older)), Or(newer, older) == And(eligible, mid > visible)))
    n, m = Ints("recent_hits older_hits")
    taken = If(n < 51, n, 51)
    rest = If(m < 51 - taken, m, 51 - taken)
    prove("按新旧顺序分批取值与一次取前 51 条等价", And(n >= 0, m >= 0),
          And(taken + rest == If(n + m < 51, n + m, 51), Implies(rest > 0, taken == n)))


def receipts():
    a, b, c, d, x = Ints("join1 read1 join2 read2 message")
    left, right = And(a < x, x <= b), And(c < x, x <= d)
    intervals = And(0 <= a, a < b, b <= MAX, 0 <= c, c < d, d <= MAX)
    merged = And(If(a < c, a, c) < x, x <= If(b > d, b, d))
    prove("相接或重叠区间合并保持每条消息的已读状态",
          And(intervals, c <= b, a <= d), merged == Or(left, right))
    prove("不相交时只需检查起点严格小于消息编号的最后一个区间",
          And(intervals, b < c), If(c < x, x <= d, left) == Or(left, right))
    previous, observed, joined = Ints("previous observed joined")
    after = If(previous > joined, previous, joined)
    old = And(joined < x, x <= previous)
    new = And(joined < x, x <= If(previous > observed, previous, observed))
    prove("乱序已读通知只增加入群后尚未覆盖的部分",
          And(previous >= 0, observed > 0, joined >= 0, observed <= MAX),
          And(Implies(old, new), And(new, Not(old)) == And(x > after, x <= observed),
              Implies(after < observed, after + 1 <= MAX)))


def queue():
    count, used, limit = Ints("count used limit")
    busy, eligible = Bool("busy"), Bool("eligible")
    excluded = Or(busy, count > 0)
    take = And(eligible, Not(excluded))
    active = And(count >= 0, used >= 0, used < limit, limit <= 16)
    prove("发件箱只取每个空闲会话的首个有效项且不会越过并发上限", active,
          And(take == And(eligible, count == 0, Not(busy)), used + If(take, 1, 0) <= limit,
              Or(excluded, take) == Or(busy, count + If(eligible, 1, 0) > 0)))
    submitted, current = Ints("submitted current")
    cleared = If(submitted < MAX, submitted + 1, MAX)
    prove("旧消息入队不会清空更晚的草稿", And(0 < submitted, submitted < current, current <= MAX),
          Not(current < cleared))


def sessions():
    key, changed, user, previous, replacement = Ints("key changed user previous replacement")
    indexed = Bool("indexed")
    valid = And(user > 0, previous >= 0, replacement >= 0, indexed == (previous == user))
    keep = And(indexed, key != changed)
    insert = And(key == changed, replacement == user)
    owner = If(key == changed, replacement, previous)
    prove("连接删除或编号重用后，用户索引仍与连接归属等价", valid,
          And(Not(And(keep, insert)), Or(keep, insert) == (owner == user)))

    sender, commit, include, revoked = map(Bool, ("sender", "commit", "include", "revoked"))
    deliver = And(commit, indexed, Or(include, Not(sender)), Not(revoked))
    suppress = Or(Not(commit), revoked, previous != user, And(sender, Not(include)))
    prove("按用户索引选中的通知与逐连接过滤结果相同", valid, deliver == Not(suppress))


def retry():
    previous, x, y = Ints("previous x y")
    bounds = And(0 <= previous, previous <= MAX, 0 < x, x <= MAX, 0 < y, y <= MAX)

    def advance(pos, mid):
        return If(pos < mid, mid, pos)

    next_pos = advance(previous, x)
    prove("已读位置重复上报不产生新通知，乱序不影响最终位置", bounds,
          And(Not(x > next_pos), advance(next_pos, x) == next_pos,
              advance(next_pos, y) == advance(advance(previous, y), x)))


if __name__ == "__main__":
    pagination()
    receipts()
    queue()
    sessions()
    retry()
