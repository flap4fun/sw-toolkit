"""FastAPI backend for SW-Toolkit Rune Optimizer & Exporter Dashboard."""

from __future__ import annotations

import hmac
import json
import re
import secrets
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

from fastapi import FastAPI, File, HTTPException, Request, UploadFile
from fastapi.responses import HTMLResponse, JSONResponse
from pydantic import BaseModel, Field

from exporter.diagnostics import run_diagnostics
from optimizer.constants import ELEMENTS, ELEMENTS_EN, RUNE_SETS, STAT_TYPES
from optimizer.parser import AccountData, compute_build_stats, load_account_file, parse_account_dict
from optimizer.sample_data import generate_sample_account, save_sample_account
from optimizer.solver import MultiOptimizeItem, OptimizeRequest, optimize_multi, optimize_single

BASE_DIR = Path(__file__).resolve().parent.parent
DATA_DIR = BASE_DIR / "data"
CERTS_DIR = BASE_DIR / "certs"
WEB_DIR = Path(__file__).resolve().parent

DATA_DIR.mkdir(parents=True, exist_ok=True)

app = FastAPI(title="魔灵召唤 Steam 导出与符文最优解工具箱")
_LAUNCH_TOKEN = secrets.token_urlsafe(32)

_SET_NAMES_EN = {info["name"]: info["en"] for info in RUNE_SETS.values()}
_SET_NAMES_ZH = {info["en"]: info["name"] for info in RUNE_SETS.values()}
_STAT_LABELS_EN = {values[1]: values[2] for values in STAT_TYPES.values()}
_STAT_LABELS_ZH = {values[2]: values[1] for values in STAT_TYPES.values()}


def _request_language(request: Request) -> str:
    """Accept only explicit Web UI languages; English is the safe default."""
    language = request.query_params.get("lang", "").lower()
    if not language:
        language = request.headers.get("accept-language", "en").split(",", 1)[0].lower()
    return "zh" if language.startswith("zh") else "en"


def _localize(value: Any, language: str, account: AccountData | None = None) -> Any:
    """Localize solver output at the Web boundary without changing desktop data."""
    if isinstance(value, list):
        return [_localize(item, language, account) for item in value]
    if not isinstance(value, dict):
        return value
    result: dict[str, Any] = {key: _localize(item, language, account) for key, item in value.items()}
    en = language == "en"
    if "set_id" in result and "set_name" in result:
        info = RUNE_SETS.get(result["set_id"], {})
        if info:
            result["set_name"] = info["en" if en else "name"]
    if "active_set_names" in result:
        names = result["active_set_names"] or []
        result["active_set_names"] = [(_SET_NAMES_EN if en else _SET_NAMES_ZH).get(name, name) for name in names]
    for field in ("label", "pri_label"):
        if field in result:
            labels = _STAT_LABELS_EN if en else _STAT_LABELS_ZH
            result[field] = labels.get(result[field], result[field])
    if "prefix" in result:
        source, _target = (_STAT_LABELS_EN, _STAT_LABELS_ZH) if en else (_STAT_LABELS_ZH, _STAT_LABELS_EN)
        for label, translated in source.items():
            if result["prefix"].startswith(label):
                result["prefix"] = translated + result["prefix"][len(label):]
                break
    if account is not None:
        names = {
            monster.name: monster.display_name(language)
            for monster in account.monsters.values()
        }
        names.update({monster.name_zh: monster.display_name(language) for monster in account.monsters.values()})
        if result.get("owner_name") == "仓库":
            result["owner_name"] = "Storage" if en else "仓库"
        elif result.get("owner_name") in names:
            result["owner_name"] = names[result["owner_name"]]
        if "unit_id" in result and result["unit_id"] in account.monsters:
            monster = account.monsters[result["unit_id"]]
            result["name"] = monster.display_name(language)
            element_key = next((key for key, value in ELEMENTS.items() if value == monster.element), 0)
            element_key = element_key or next((key for key, value in ELEMENTS_EN.items() if value == monster.element), 0)
            result["element"] = (ELEMENTS_EN if en else ELEMENTS).get(element_key, monster.element)
    if "message" in result and result["message"]:
        message = result["message"]
        translations = {
            "没有找到同时满足所有套装和属性下限的搭配，建议适当放宽最低属性或套装要求。":
                "No build satisfies all set and minimum-stat requirements. Try relaxing them.",
            "未选择任何魔灵。": "No monsters selected.",
            "多只魔灵在当前约束下符文冲突无法同时满足，请适当放宽某只魔灵的套装或最低属性。":
                "No conflict-free assignment satisfies all monsters. Try relaxing set or minimum-stat requirements.",
        }
        if en:
            result["message"] = translations.get(message, message)
            match = re.fullmatch(r"(.*) 号位没有符合筛选条件的符文。", message)
            if match:
                result["message"] = f"No runes in slot {match.group(1)} match the filters."
            match = re.fullmatch(r"魔灵「(.*)」单独求解时无可行方案，请先放宽其约束条件。", message)
            if match:
                monster = next((m for m in account.monsters.values() if m.name == match.group(1) or m.name_zh == match.group(1)), None) if account else None
                name = monster.display_name("en") if monster else match.group(1)
                result["message"] = f"No feasible build for {name}. Relax its constraints first."
    return result


def _is_loopback_host(host: str) -> bool:
    if not host:
        return False
    if host.startswith("["):
        end = host.find("]")
        if end < 0:
            return False
        hostname = host[1:end]
        remainder = host[end + 1 :]
        if remainder and (not remainder.startswith(":") or not remainder[1:].isdigit()):
            return False
    else:
        hostname, separator, port = host.partition(":")
        if separator and (not port.isdigit() or ":" in port):
            return False
    return hostname.lower() in {"127.0.0.1", "localhost", "::1"}


def _origin_matches_host(origin: str, host: str) -> bool:
    if not origin:
        return False
    try:
        parsed = urlsplit(origin)
    except ValueError:
        return False
    return (
        parsed.scheme == "http"
        and parsed.netloc.lower() == host.lower()
        and parsed.hostname in {"127.0.0.1", "localhost", "::1"}
        and parsed.username is None
        and parsed.password is None
        and parsed.path == ""
        and parsed.query == ""
        and parsed.fragment == ""
    )


@app.middleware("http")
async def local_api_guard(request: Request, call_next):
    host = request.headers.get("host", "")
    if not _is_loopback_host(host):
        return JSONResponse(status_code=403, content={"detail": "不允许的 Host 请求头"})

    origin = request.headers.get("origin")
    if origin is not None and not _origin_matches_host(origin, host):
        return JSONResponse(status_code=403, content={"detail": "不允许的 Origin 请求头"})

    if request.url.path.startswith("/api/"):
        supplied = request.headers.get("x-sw-token")
        if supplied is None or not hmac.compare_digest(
            supplied.encode("utf-8"), _LAUNCH_TOKEN.encode("ascii")
        ):
            return JSONResponse(status_code=403, content={"detail": "无效或缺少 Web 启动令牌"})

    return await call_next(request)

# In-memory active account state
_STATE: dict[str, Any] = {
    "account": None,
    "locked_unit_ids": set(),
    "locked_rune_ids": set(),
}


def _get_account() -> AccountData:
    acc = _STATE["account"]
    if acc is None:
        latest = DATA_DIR / "latest.json"
        if latest.exists():
            acc = load_account_file(latest)
            _STATE["account"] = acc
        else:
            raise HTTPException(status_code=400, detail="尚未加载账号 JSON 数据，请先导入或加载演示数据。")
    return acc


class SingleOptPayload(BaseModel):
    unit_id: int
    required_sets: list[int] = Field(default_factory=list)
    slot2_main: list[int] = Field(default_factory=list)
    slot4_main: list[int] = Field(default_factory=list)
    slot6_main: list[int] = Field(default_factory=list)
    min_stats: dict[str, int] = Field(default_factory=dict)
    max_stats: dict[str, int] = Field(default_factory=dict)
    objective: str = "damage"
    weights: dict[str, float] = Field(default_factory=dict)
    simulate_15: bool = True
    spd_tower_pct: int = 0
    min_stars: int = 5
    min_upgrade: int = 0
    include_equipped: bool = True
    use_locks: bool = True
    top_n: int = Field(default=30, ge=1)
    per_slot_limit: int = Field(default=18, ge=1)


class MultiItemPayload(BaseModel):
    spec: SingleOptPayload
    priority: float = 1.0


class MultiOptPayload(BaseModel):
    items: list[MultiItemPayload]


class LockPayload(BaseModel):
    unit_id: int | None = None
    rune_ids: list[int] = Field(default_factory=list)
    locked: bool = True


class LoadFilePayload(BaseModel):
    filename: str


@app.get("/", response_class=HTMLResponse)
def index() -> str:
    html = (WEB_DIR / "index.html").read_text(encoding="utf-8")
    return html.replace("{{SW_TOKEN}}", _LAUNCH_TOKEN)


@app.get("/api/meta")
def get_meta(request: Request) -> dict[str, Any]:
    language = _request_language(request)
    json_files = sorted(
        [p.name for p in DATA_DIR.glob("*.json")],
        key=lambda n: (n != "latest.json", n),
    )
    return _localize({
        "rune_sets": {sid: {**info, "name": info["en" if language == "en" else "name"]} for sid, info in RUNE_SETS.items()},
        "stat_types": {k: {"key": v[0], "label": v[2 if language == "en" else 1]} for k, v in STAT_TYPES.items()},
        "data_files": json_files,
        "has_account": _STATE["account"] is not None,
    }, language)


@app.get("/api/exporter/diagnostics")
def get_diagnostics() -> dict[str, Any]:
    return run_diagnostics(CERTS_DIR)


@app.post("/api/account/load-sample")
def load_sample() -> dict[str, Any]:
    sample_path = DATA_DIR / "sample-demo.json"
    if not sample_path.exists():
        save_sample_account(sample_path)
    raw = generate_sample_account()
    acc = parse_account_dict(raw, source_file=str(sample_path))
    _STATE["account"] = acc
    _STATE["locked_unit_ids"] = set()
    _STATE["locked_rune_ids"] = set()
    return {"ok": True, "summary": acc.summary()}


@app.post("/api/account/load-file")
def load_file(payload: LoadFilePayload) -> dict[str, Any]:
    target = (DATA_DIR / Path(payload.filename).name).resolve()
    if not target.exists() or target.parent != DATA_DIR.resolve():
        raise HTTPException(status_code=404, detail=f"找不到文件: {payload.filename}")
    acc = load_account_file(target)
    _STATE["account"] = acc
    _STATE["locked_unit_ids"] = set()
    _STATE["locked_rune_ids"] = set()
    return {"ok": True, "summary": acc.summary()}


@app.post("/api/account/upload")
async def upload_account(file: UploadFile = File(...)) -> dict[str, Any]:
    raw_bytes = await file.read()
    try:
        data = json.loads(raw_bytes.decode("utf-8"))
    except Exception as exc:
        raise HTTPException(status_code=400, detail=f"JSON 解析失败: {exc}") from exc

    if "unit_list" not in data:
        raise HTTPException(status_code=400, detail="无效的魔灵召唤账号 JSON（缺少 unit_list 字段）。")

    save_name = Path(file.filename or "uploaded.json").name
    save_path = DATA_DIR / save_name
    save_path.write_bytes(raw_bytes)
    acc = parse_account_dict(data, source_file=str(save_path))
    _STATE["account"] = acc
    _STATE["locked_unit_ids"] = set()
    _STATE["locked_rune_ids"] = set()
    return {"ok": True, "summary": acc.summary()}


@app.get("/api/account")
def get_account(request: Request) -> dict[str, Any]:
    acc = _get_account()
    language = _request_language(request)
    monsters_out = []
    for mon in sorted(acc.monsters.values(), key=lambda m: (-m.stars, -m.level, -len(m.equipped_rune_ids), m.name)):
        eq = [acc.runes[rid] for rid in mon.equipped_rune_ids if rid in acc.runes]
        cur = compute_build_stats(mon, eq, simulate_15=False)
        d = mon.to_dict(current_stats=cur)
        d["locked"] = mon.unit_id in _STATE["locked_unit_ids"]
        monsters_out.append(d)

    runes_out = []
    for r in sorted(acc.runes.values(), key=lambda x: (-x.efficiency, -x.stars, -x.upgrade))[:300]:
        owner = acc.monsters[r.occupied_id].name if r.occupied_id in acc.monsters else "仓库"
        rd = r.to_dict(owner_name=owner)
        rd["locked"] = r.rune_id in _STATE["locked_rune_ids"]
        runes_out.append(rd)

    return _localize({
        "summary": acc.summary(),
        "monsters": monsters_out,
        "top_runes": runes_out,
        "locked_unit_ids": sorted(_STATE["locked_unit_ids"]),
        "locked_rune_ids": sorted(_STATE["locked_rune_ids"]),
    }, language, acc)


@app.post("/api/account/lock")
def toggle_lock(payload: LockPayload) -> dict[str, Any]:
    if payload.unit_id is not None:
        if payload.locked:
            _STATE["locked_unit_ids"].add(payload.unit_id)
        else:
            _STATE["locked_unit_ids"].discard(payload.unit_id)
    for rid in payload.rune_ids:
        if payload.locked:
            _STATE["locked_rune_ids"].add(rid)
        else:
            _STATE["locked_rune_ids"].discard(rid)
    return {
        "ok": True,
        "locked_unit_ids": sorted(_STATE["locked_unit_ids"]),
        "locked_rune_ids": sorted(_STATE["locked_rune_ids"]),
    }


def _to_opt_req(p: SingleOptPayload) -> OptimizeRequest:
    return OptimizeRequest(
        unit_id=p.unit_id,
        required_sets=p.required_sets,
        slot2_main=p.slot2_main,
        slot4_main=p.slot4_main,
        slot6_main=p.slot6_main,
        min_stats={k: v for k, v in p.min_stats.items() if v and v > 0},
        max_stats={k: v for k, v in p.max_stats.items() if v and v > 0},
        objective=p.objective,
        weights=p.weights or {
            "hp": 0.02, "atk": 0.5, "def": 0.4, "spd": 8.0, "cr": 10.0, "cd": 6.0, "res": 2.0, "acc": 3.0
        },
        simulate_15=p.simulate_15,
        spd_tower_pct=p.spd_tower_pct,
        min_stars=p.min_stars,
        min_upgrade=p.min_upgrade,
        include_equipped=p.include_equipped,
        locked_unit_ids=list(_STATE["locked_unit_ids"]) if p.use_locks else [],
        excluded_rune_ids=list(_STATE["locked_rune_ids"]) if p.use_locks else [],
        top_n=p.top_n,
        per_slot_limit=p.per_slot_limit,
    )


@app.post("/api/optimize/single")
def api_optimize_single(payload: SingleOptPayload, request: Request) -> dict[str, Any]:
    acc = _get_account()
    try:
        return _localize(optimize_single(acc, _to_opt_req(payload)), _request_language(request), acc)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@app.post("/api/optimize/multi")
def api_optimize_multi(payload: MultiOptPayload, request: Request) -> dict[str, Any]:
    acc = _get_account()
    items = [MultiOptimizeItem(spec=_to_opt_req(it.spec), priority=it.priority) for it in payload.items]
    try:
        return _localize(optimize_multi(acc, items), _request_language(request), acc)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
