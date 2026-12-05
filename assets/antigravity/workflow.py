# Oak's runtime for Antigravity's run_workflow: runs a workflow script (its
# primitives as the run-workflow skill documents them), asking Oak for each
# agent's run over the control channel (this process's stdin and its stdout
# as it started; the script's own output goes to OAK_WF_OUTPUT).
import ast
import asyncio
import json
import linecache
import os
import sys
import threading
import traceback

_ctl_out = os.fdopen(os.dup(1), "w", buffering=1, encoding="utf-8")
_ctl_in = sys.stdin
_out = os.open(os.environ["OAK_WF_OUTPUT"], os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644)
os.dup2(_out, 1)
os.dup2(_out, 2)
sys.stdout = os.fdopen(1, "w", buffering=1, encoding="utf-8", closefd=False)
sys.stderr = os.fdopen(2, "w", buffering=1, encoding="utf-8", closefd=False)
sys.stdin = open(os.devnull)

_lock = threading.Lock()
_pending = {}
_next = [0]
_logs = []
_loop = None


def _send(msg):
    with _lock:
        _ctl_out.write(json.dumps(msg) + "\n")
        _ctl_out.flush()


def _reader():
    for line in _ctl_in:
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        fut = _pending.pop(msg.get("id"), None)
        if fut is not None:
            _loop.call_soon_threadsafe(_settle, fut, msg)


def _settle(fut, msg):
    if fut.done():
        return
    if msg.get("ok"):
        fut.set_result(msg)
    else:
        fut.set_exception(WorkflowError(msg.get("error") or "failed"))


async def _ask(op, **kw):
    _next[0] += 1
    n = _next[0]
    fut = _loop.create_future()
    _pending[n] = fut
    _send(dict(kw, op=op, id=n))
    try:
        return await fut
    except asyncio.CancelledError:
        _send({"op": "cancel", "of": n})
        raise


class WorkflowError(Exception):
    pass


class ToolError(Exception):
    def __init__(self, tool, message, denied=False):
        super().__init__(f"{tool}: {message}")
        self.tool, self.message, self.denied = tool, message, denied


class Step(dict):
    def __getattr__(self, k):
        return self.get(k)


def log(*args):
    line = " ".join(str(a) for a in args)
    _logs.append(line)
    _send({"op": "log", "text": line})


def phase(name):
    log(f"[phase] {name}")


def _show(v):
    return v if isinstance(v, str) else json.dumps(v, ensure_ascii=False)


_agents = [0]


class _Turn:
    """One run of an agent: lazy, runs once, however often awaited."""

    def __init__(self, agent, prompt, schema):
        self.agent, self.prompt, self.schema, self.task = agent, prompt, schema, None

    def __await__(self):
        if self.task is None:
            self.task = asyncio.ensure_future(self.agent._run(self.prompt, self.schema))
        return self.task.__await__()


class Agent:
    def __init__(self, prompt=None, schema=None, role=None, type_name="self", workspace="inherit", model=None):
        if workspace not in ("inherit", "branch", "share"):
            raise ValueError(f"workspace must be inherit, branch or share, not {workspace!r}")
        _agents[0] += 1
        self.key, self.prompt, self.schema, self.role = _agents[0], prompt, schema, role
        self.type_name, self.workspace, self.model = type_name, workspace, model
        self.turns, self.called, self.awaited, self.lock = 0, False, None, None

    def _label(self, prompt):
        if self.role:
            return self.role
        return (prompt or "").strip().split("\n")[0][:80]

    async def _run(self, prompt, schema):
        if self.lock is None:
            self.lock = asyncio.Lock()
        async with self.lock:
            if schema is None:
                schema = self.schema
            if schema is None:
                raise WorkflowError("agent() needs a schema for its result")
            if isinstance(schema, str):
                schema = json.loads(schema)
            if self.called and self.turns == 0 and self.prompt:
                prompt = f"{self.prompt}\n\n{prompt}"
            self.turns += 1
            label = self._label(prompt if not self.called else (self.role or prompt))
            try:
                r = await _ask("agent", key=self.key, prompt=prompt, schema=schema, role=self.role,
                               type_name=self.type_name, model=self.model, label=label)
            except WorkflowError as e:
                log(f"[agent:{self.type_name}] {label}: failed: {e}")
                raise
            log(f"[agent:{self.type_name}] {label}: done ({r.get('conv')}): {_show(r.get('result'))}")
            return r.get("result")

    def __await__(self):
        if self.called:
            raise WorkflowError("an agent is either awaited or called, not both")
        if self.awaited is None:
            self.awaited = _Turn(self, self.prompt, self.schema)
        return self.awaited.__await__()

    def __call__(self, prompt, schema=None):
        if self.awaited is not None:
            raise WorkflowError("an agent is either awaited or called, not both")
        self.called = True
        return _Turn(self, prompt, schema)

    def __del__(self):
        try:
            _send({"op": "end", "key": self.key})
        except Exception:
            pass


def agent(prompt=None, schema=None, role=None, type_name="self", workspace="inherit", model=None):
    return Agent(prompt, schema, role, type_name, workspace, model)


def parallel(items, fn):
    async def run():
        tasks = [asyncio.ensure_future(_awaitable(fn(i))) for i in items]
        try:
            return await asyncio.gather(*tasks)
        except BaseException:
            for t in tasks:
                t.cancel()
            raise
    return run()


def pipeline(items, fn):
    async def run():
        return [await _awaitable(fn(i)) for i in items]
    return run()


async def _awaitable(x):
    return await x


async def trajectory(last=None, types=None, tools=None, min_index=None, max_index=None):
    r = await _ask("trajectory")
    steps = [Step(s) for s in r.get("steps", [])]
    if min_index is not None:
        steps = [s for s in steps if s["index"] >= min_index]
    if max_index is not None:
        steps = [s for s in steps if s["index"] <= max_index]
    if types:
        steps = [s for s in steps if s.get("type") in types]
    if tools:
        steps = [s for s in steps if s.get("tool") in tools]
    if last is not None:
        steps = steps[-last:]
    return steps


def call_tool(name, **args):
    async def run():
        raise ToolError(name, "no tools are available to call_tool", denied=True)
    return run()


def _main():
    global _loop
    path = os.environ["OAK_WF_SCRIPT"]
    with open(path, encoding="utf-8") as f:
        src = f.read()
    lines = src.splitlines(True)
    linecache.cache["<workflow>"] = (len(src), None, lines, "<workflow>")
    g = {
        "__name__": "__main__", "log": log, "phase": phase, "agent": agent, "parallel": parallel,
        "pipeline": pipeline, "trajectory": trajectory, "call_tool": call_tool, "ToolError": ToolError,
        "WorkflowError": WorkflowError, "args": json.loads(os.environ.get("OAK_WF_ARGS") or "{}"),
        "CONVERSATION_ID": os.environ.get("CONVERSATION_ID", ""), "STEP_INDEX": int(os.environ.get("STEP_INDEX") or 0),
        "WORKSPACES": tuple(json.loads(os.environ.get("OAK_WF_WORKSPACES") or "[]")),
    }
    _loop = asyncio.new_event_loop()
    asyncio.set_event_loop(_loop)
    threading.Thread(target=_reader, daemon=True).start()
    result = {"op": "done", "ok": True, "logs": _logs}
    try:
        tree = ast.parse(src, "<workflow>")
        if tree.body and isinstance(tree.body[-1], ast.Expr):
            last = tree.body[-1]
            tree.body[-1] = ast.copy_location(
                ast.Assign(targets=[ast.Name("__wf_result__", ast.Store())], value=last.value), last)
            ast.fix_missing_locations(tree)
        code = compile(tree, "<workflow>", "exec", flags=getattr(ast, "PyCF_ALLOW_TOP_LEVEL_AWAIT", 0))
        r = eval(code, g)
        if asyncio.iscoroutine(r):
            _loop.run_until_complete(r)
        if g.get("__wf_result__") is not None:
            result["value"] = repr(g["__wf_result__"])
    except BaseException as e:
        frames = [f for f in traceback.extract_tb(e.__traceback__) if f.filename == "<workflow>"]
        line = frames[-1].lineno if frames else getattr(e, "lineno", None) or 0
        # (Without newer Pythons' ^~~ markers under the line.)
        tb = "\n".join(l for l in "".join(traceback.format_list(frames)).rstrip("\n").split("\n") if l.strip(" ^~"))
        if isinstance(e, SyntaxError):
            msg = f"SyntaxError: {e.msg}"
        else:
            msg = f"{type(e).__name__}: {e}"
        text = f"workflow execution failed (line {line}): {msg}"
        if tb:
            text += "\nTraceback (most recent call last):\n" + tb
        result = {"op": "done", "ok": False, "error": text, "logs": _logs}
    sys.stdout.flush()
    sys.stderr.flush()
    _send(result)


_main()
