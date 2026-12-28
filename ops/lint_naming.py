import re

SNAKE = re.compile(r"[a-z][a-z0-9]*(?:_[a-z0-9]+)*")
MEMBER = re.compile(r"[a-z][a-z0-9]*(?:_[a-z0-9]+)*_")
CONSTANT = re.compile(r"k[A-Z][A-Za-z0-9]*")
TYPE_PARAMETER = re.compile(r"T(?:[A-Z][A-Za-z0-9]*)?")
MACRO = re.compile(r"[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*")
CAMEL = re.compile(r"[a-z][a-z0-9]*[A-Z]\w*")
WORD = re.compile(r"[A-Za-z_]\w*")
TOKEN = re.compile(r"[A-Za-z_]\w*|::|->|&&|\.\.\.|[^\sA-Za-z_]")
OVERRIDE = re.compile(r"(\w+)\s*\((?:[^()]|\([^()]*\))*\)\s*(?:const\s*)?(?:noexcept\s*)?(?:&\s*)?override\b")
RECORDS = ("class", "struct", "union")
NOT_TYPES = {
    "return", "co_return", "co_await", "co_yield", "else", "case", "goto", "new", "delete", "throw", "emit",
    "sizeof", "alignof", "decltype", "typeid", "not", "and", "or", "using", "namespace", "typename", "template",
    "public", "private", "protected", "operator", "requires",
}
NOT_FIELDS = {"using", "friend", "static", "typedef", "template", "enum", "Q_OBJECT", "~"} | set(RECORDS)


def tokens(code):
    result = []
    line = 1
    last = 0
    for match in TOKEN.finditer(code):
        line += code.count("\n", last, match.start())
        last = match.start()
        result.append((match.group(0), line))
    return result


def closing(items, start, opening, close):
    depth = 0
    for i in range(start, len(items)):
        depth += (items[i][0] == opening) - (items[i][0] == close)
        if depth == 0:
            return i
    return len(items) - 1


def top_level(items):
    depth = 0
    for text, line in items:
        if text in "([{<":
            depth += 1
        elif text in ")]}>":
            depth -= 1
        yield depth, text, line


def overrides(codes):
    return {name for code in codes for name in OVERRIDE.findall(code)}


class checker:
    def __init__(self, path, code, overridden):
        self.scopes = []
        self.path = path
        self.overridden = overridden
        self.problems = []
        for number, text in enumerate(code.split("\n"), 1):
            define = re.match(r"\s*#\s*define\s+(\w+)", text)
            if define:
                self.expect(define.group(1), number, MACRO, "UPPER_SNAKE_CASE")
        self.items = tokens(re.sub(r"^[ \t]*#.*$", "", code, flags=re.M))
        self.words = [text for text, _ in self.items]

    def expect(self, name, line, pattern, rule):
        if not pattern.fullmatch(name):
            self.problems.append(f"{self.path}:{line}: {name} 应使用 {rule}")

    def run(self):
        self.scopes = []
        statement = 0
        record = None
        parentheses = 0
        i = 0
        while i < len(self.items):
            text, line = self.items[i]
            if text == "template" and self.word(i + 1) == "<":
                end = closing(self.items, i + 1, "<", ">")
                self.template_parameters(self.items[i + 2 : end])
                i = end + 1
                continue
            if text == "enum":
                end = self.enumeration(i)
                if end:
                    i = end + 1
                    continue
            if text in RECORDS + ("namespace",) and self.word(i - 1) not in ("<", ",", "(", "friend"):
                record = self.type_name(i) or record
            if text == "using" and self.word(i + 2) == "=":
                self.expect(self.word(i + 1), line, SNAKE, "snake_case")
            if text == "constexpr" and self.word(i - 1) not in ("if", "("):
                self.constant(i + 1)
            if CAMEL.fullmatch(text) and not CONSTANT.fullmatch(text) and text not in self.overridden:
                self.camel(i)
            if text == "(":
                parentheses += 1
            elif text == ")":
                parentheses -= 1
            elif text == "{":
                kind = "inner" if parentheses or (self.scopes and self.scopes[-1][0] in ("function", "inner")) else record or self.body(statement, i)
                self.scopes.append((kind, parentheses))
                parentheses = 0
                record = None
                if kind != "inner":
                    statement = i + 1
            elif text == "}":
                kind, parentheses = self.scopes.pop() if self.scopes else ("function", 0)
                if kind != "inner":
                    statement = i + 1
                    record = None
            elif self.scopes and self.scopes[-1][0] == "inner":
                pass
            elif text == ";" or (text == ":" and self.word(i - 1) in ("public", "private", "protected", "signals", "slots")):
                if self.scopes and self.scopes[-1][0] in RECORDS and text == ";":
                    self.fields(self.items[statement:i], self.scopes[-1][0])
                statement = i + 1
                record = None
            i += 1
        return self.problems

    def body(self, start, end):
        heads = [text for depth, text, _ in top_level(self.items[start:end]) if depth == 0 or (depth == 1 and text in "([<")]
        if "=" in heads or (end and WORD.fullmatch(self.word(end - 1)) and "(" not in heads):
            return "inner"
        return "function"

    def word(self, i):
        return self.words[i] if 0 <= i < len(self.words) else ""

    def type_name(self, i):
        j = i + 1
        while self.word(j) == "[":
            j = closing(self.items, j, "[", "]") + 1
        if not WORD.fullmatch(self.word(j)):
            return self.words[i]
        name, line = self.items[j]
        while self.word(j + 1) == "::":
            j += 2
            name, line = self.items[j]
        forward = self.word(j + 1) == ";"
        if name != "final" and not (forward and name.startswith("Q")):
            self.expect(name, line, SNAKE, "snake_case")
        return None if forward else self.words[i]

    def enumeration(self, i):
        j = i + 1
        if self.word(j) in ("class", "struct"):
            j += 1
        while self.word(j) == "[":
            j = closing(self.items, j, "[", "]") + 1
        if WORD.fullmatch(self.word(j)):
            self.expect(self.word(j), self.items[j][1], SNAKE, "snake_case")
        while self.word(j) not in ("{", ";", ""):
            j += 1
        if self.word(j) != "{":
            return None
        end = closing(self.items, j, "{", "}")
        expecting = True
        for depth, text, line in top_level(self.items[j + 1 : end]):
            if depth == 0 and text == ",":
                expecting = True
            elif depth == 0 and expecting and WORD.fullmatch(text):
                self.expect(text, line, CONSTANT, "kPascalCase")
                expecting = False
        return end

    def template_parameters(self, items):
        piece = []
        for depth, text, line in list(top_level(items)) + [(0, ",", 0)]:
            if depth == 0 and text == ",":
                head = [t for t in piece[: next((k for k, t in enumerate(piece) if t[0] == "="), len(piece))] if WORD.fullmatch(t[0])]
                if len(head) >= 2:
                    name, at = head[-1]
                    if head[0][0] in ("class", "typename") or TYPE_PARAMETER.fullmatch(name):
                        self.expect(name, at, TYPE_PARAMETER, "TPascalCase")
                    else:
                        self.expect(name, at, CONSTANT, "kPascalCase")
                piece = []
            else:
                piece.append((text, line))

    def constant(self, start):
        name = None
        for depth, text, line in top_level(self.items[start:]):
            if depth == 0 and text in ("=", "{", ";", ":"):
                break
            if depth == 1 and text in ("(", "["):
                if text == "(":
                    return
                break
            if depth == 0 and WORD.fullmatch(text):
                name = (text, line)
        if name:
            self.expect(name[0], name[1], CONSTANT, "kPascalCase")

    def fields(self, items, record):
        if not items or items[0][0] in NOT_FIELDS or any(t in ("constexpr", "operator") for t, _ in items):
            return
        name = None
        for depth, text, line in top_level(items):
            if depth == 1 and text == "(":
                return
            if depth == 0 and text in ("=", "{", ":"):
                break
            if depth == 0 and text == "," and name:
                self.field(name, record)
                name = None
            elif depth == 0 and WORD.fullmatch(text):
                name = (text, line)
        if name and len(items) > 1:
            self.field(name, record)

    def field(self, name, record):
        if record == "class":
            self.expect(name[0], name[1], MEMBER, "snake_case_")
        else:
            self.expect(name[0], name[1], SNAKE, "snake_case")

    def camel(self, i):
        before = self.word(i - 1)
        after = self.word(i + 1)
        if after not in ("=", "{", ";", ",", ")", "(", "[", ":") or before in NOT_TYPES:
            return
        if before == "," and after == "=":
            before = "int"
        if not (WORD.fullmatch(before) or before in (">", "*", "&", "&&")):
            return
        if after == "(" and (before in ("*", "&", "&&") and self.scopes and self.scopes[-1][0] in ("function", "inner")):
            return
        if after == "(" and self.scopes and self.scopes[-1][0] in ("function", "inner") and not WORD.fullmatch(before):
            return
        self.expect(self.words[i], self.items[i][1], SNAKE, "snake_case")


def naming(path, code, overridden):
    return checker(path, code, overridden).run()
