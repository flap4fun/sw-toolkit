use serde_json::{json, Value};
use std::collections::HashSet;

/// Apply one captured gateway request/response pair to the last full account
/// snapshot. Com2uS only sends the complete box on login, so in-game changes
/// must be folded into that snapshot from the smaller live API responses.
pub fn apply_live_update(snapshot: &mut Value, request: &Value, response: &Value) -> bool {
    if let Some(code) = response.get("ret_code").and_then(Value::as_i64) {
        if code != 0 {
            return false;
        }
    }

    let command = request
        .get("command")
        .and_then(Value::as_str)
        .or_else(|| response.get("command").and_then(Value::as_str))
        .unwrap_or("");

    if is_ignored_command(command) {
        return false;
    }

    let changed = if is_dimension_arena_command(command) {
        apply_dimension_arena_update(snapshot, command, request, response)
    } else if is_battle_result_command(command) {
        apply_battle_result(snapshot, response)
    } else if command.starts_with("SacrificeUnit") {
        apply_unit_consume_and_upgrade(snapshot, request, response)
    } else if command.starts_with("AwakenUnit") {
        apply_awaken_update(snapshot, response)
    } else {
        match command {
            "UpgradeRune"
            | "UpgradeRune_v2"
            | "upgradeRune_v2"
            | "AmplifyRune"
            | "AmplifyRune_v2"
            | "ConvertRune"
            | "ConvertRune_v2"
            | "ConfirmRune"
            | "ConfirmRune_v2"
            | "CraftRune"
            | "CraftRune_v2"
            | "ReappraiseRune"
            | "ConfirmReappraiseRune" => apply_rune_update(snapshot, response),

            "SellRune" | "SellRuneList" => {
                let ids = collect_request_ids(request, &["rune_id_list", "rune_id"], &["rune_id"]);
                remove_runes(snapshot, &ids)
            }

            "UpdateUnitEquip" | "UpdateUnitEquip_v2" | "EquipRuneList" | "EquipRuneList_v2"
            | "SetRuneEquipList" | "EquipRuneSet" | "RuneEquip" | "EquipRune" | "UnequipRune"
            | "UnequipRuneList" => apply_rune_equip_command(snapshot, command, request, response),

            "UpgradeArtifact" | "UpgradeArtifact_v2" | "ConvertArtifact" | "ConvertArtifact_v2"
            | "ConfirmArtifact" | "CraftArtifact" => apply_artifact_update(snapshot, response),

            "SellArtifact" | "SellArtifactList" => {
                let ids = collect_request_ids(
                    request,
                    &[
                        "artifact_id_list",
                        "rid_list",
                        "artifact_ids",
                        "rid",
                        "artifact_id",
                    ],
                    &["rid", "artifact_id"],
                );
                remove_artifacts(snapshot, &ids)
            }

            "EquipArtifact"
            | "EquipArtifactList"
            | "UpdateArtifactEquip"
            | "UnequipArtifact"
            | "UnequipArtifactList" => {
                apply_artifact_equip_command(snapshot, command, request, response)
            }

            "UpgradeUnit" | "PowerUpUnit" | "PowerUpUnit_v2" | "EvolveUnit" | "EvolutionUnit"
            | "EvolutionUnit_v2" | "SkillLevelUp" | "CombineUnit" | "FuseUnit" => {
                apply_unit_consume_and_upgrade(snapshot, request, response)
            }

            "UnsummonUnit" => {
                let ids = collect_request_ids(request, &["unit_id_list", "unit_id"], &["unit_id"]);
                remove_units(snapshot, &ids)
            }

            "SecondAwakenUnit"
            | "DimensionHoleSecondAwaken"
            | "AwakenDimensionHoleUnit"
            | "ChangeHomunculusName"
            | "UpgradeHomunculusSkill"
            | "ResetHomunculusSkill" => apply_awaken_update(snapshot, response),

            "SummonUnit" | "SummonUnit_v2" | "SummonSocialUnit" | "PieceSummon"
            | "SummonUnitByPiece" | "BuyUnit" | "ReceiveMail" | "ReceiveMailList"
            | "ReceiveEventReward" | "BuyBlackMarketItem" | "BuyShopItem" => {
                let mut mutated = apply_unit_delta_fields(snapshot, response);
                mutated |= reconcile_rune_collection(snapshot, response.get("runes"));
                mutated |= reconcile_artifact_collection(snapshot, response.get("artifacts"));
                mutated |= apply_changed_item_list(snapshot, response);
                mutated |= apply_reward_payload(snapshot, response);
                mutated
            }

            "MoveUnitBuilding" => apply_unit_building_moves(snapshot, request, response),

            "getUnitStorageList"
            | "GetWizardDataPart1"
            | "StoreUnitToStorage"
            | "MoveUnitToStorage"
            | "TakeUnitFromStorage" => apply_storage_command(snapshot, command, response),

            _ => apply_generic_delta(snapshot, response),
        }
    };

    if changed {
        merge_metadata(snapshot, response);
    }
    changed
}

fn is_ignored_command(command: &str) -> bool {
    if command.is_empty()
        || command.starts_with("arenav2_")
        || (command.starts_with("Battle") && command.ends_with("Start"))
        || command.starts_with("GetRta")
    {
        return true;
    }
    matches!(
        command,
        "UpdateAlive"
            | "UpdateAlive_V2"
            | "GetEventTimeTable"
            | "GetMailList"
            | "getInstanceList"
            | "CheckDarkPortalStatus"
            | "GetServerStatus"
            | "VisitFriend"
            | "GetFriendList"
            | "GetFriendRecommendedList"
            | "GetGuildMemberList"
            | "GetArenaLog"
            | "GetArenaUnitList"
            | "GetArenaWizardList"
    )
}

fn is_dimension_arena_command(command: &str) -> bool {
    command.starts_with("dimensionarena_")
}

fn is_battle_result_command(command: &str) -> bool {
    (command.starts_with("Battle") && command.to_ascii_lowercase().contains("result"))
        || matches!(
            command,
            "GetRepeatBattleResult"
                | "EndRepeatBattle"
                | "FinishRepeatBattle"
                | "BattleRepeatResult"
        )
}

/// Preserve every Dimension Arena response in the account snapshot. The mode
/// uses a separate seasonal collection, deck and rune pool, so these payloads
/// must not be folded into the normal monster/rune lists.
fn apply_dimension_arena_update(
    snapshot: &mut Value,
    command: &str,
    request: &Value,
    response: &Value,
) -> bool {
    let Some(snapshot_obj) = snapshot.as_object_mut() else {
        return false;
    };

    {
        let entry = snapshot_obj
            .entry("dimension_arena".to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if !entry.is_object() {
            *entry = json!({});
        }
        let da = entry.as_object_mut().expect("dimension_arena object");
        let commands = da
            .entry("commands".to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if !commands.is_object() {
            *commands = json!({});
        }
        commands.as_object_mut().expect("commands object").insert(
            command.to_string(),
            json!({
                "request": request,
                "response": response,
            }),
        );
    }

    // Keep compatibility with the existing top-level Dimension Arena fields
    // that are already present in login snapshots.
    if let Some(response_obj) = response.as_object() {
        for (key, value) in response_obj {
            if key.starts_with("dimension_arena_") || key == "dimensionarena" {
                snapshot_obj.insert(key.clone(), value.clone());
            }
        }
    }

    true
}

fn apply_battle_result(snapshot: &mut Value, response: &Value) -> bool {
    let mut changed = apply_unit_list(snapshot, response.get("unit_list"));
    changed |= apply_changed_item_list(snapshot, response);
    changed |= apply_reward_payload(snapshot, response);
    changed
}

fn apply_rune_update(snapshot: &mut Value, response: &Value) -> bool {
    let mut changed = false;
    if let Some(rune) = response.get("rune") {
        changed |= reconcile_rune(snapshot, rune);
    }
    changed |= reconcile_rune_collection(snapshot, response.get("runes"));
    changed |= reconcile_rune_collection(snapshot, response.get("rune_list"));
    changed |= apply_changed_item_list(snapshot, response);
    changed
}

fn apply_artifact_update(snapshot: &mut Value, response: &Value) -> bool {
    let mut changed = false;
    if let Some(artifact) = response.get("artifact") {
        changed |= reconcile_artifact(snapshot, artifact);
    }
    changed |= reconcile_artifact_collection(snapshot, response.get("artifacts"));
    changed |= reconcile_artifact_collection(snapshot, response.get("artifact_list"));
    changed |= apply_changed_item_list(snapshot, response);
    changed
}

fn apply_rune_equip_command(
    snapshot: &mut Value,
    command: &str,
    request: &Value,
    response: &Value,
) -> bool {
    let has_response_payload = response.get("unit_info").is_some_and(|v| !v.is_null())
        || response.get("unit").is_some_and(|v| !v.is_null())
        || response.get("target_unit").is_some_and(|v| !v.is_null())
        || response.get("unit_list").is_some_and(|v| !v.is_null())
        || response.get("runes").is_some_and(|v| !v.is_null())
        || response.get("rune_list").is_some_and(|v| !v.is_null());

    if has_response_payload {
        let mut changed = apply_unit_delta_fields(snapshot, response);
        changed |= reconcile_rune_collection(snapshot, response.get("runes"));
        changed |= reconcile_rune_collection(snapshot, response.get("rune_list"));
        return changed;
    }

    if matches!(command, "UnequipRune" | "UnequipRuneList") {
        let ids = collect_request_ids(request, &["rune_id_list", "rune_id"], &["rune_id"]);
        let mut changed = false;
        for id in ids {
            changed |= unequip_rune_by_id(snapshot, id);
        }
        return changed;
    }

    let mut changed = false;
    let unequip_ids = collect_request_ids(request, &["unequip_rune_id_list"], &["rune_id"]);
    for id in unequip_ids {
        changed |= unequip_rune_by_id(snapshot, id);
    }

    if let Some(target_uid) = request.get("unit_id").and_then(Value::as_i64) {
        let equip_ids = collect_request_ids(request, &["rune_id_list", "rune_id"], &["rune_id"]);
        for rid in equip_ids {
            changed |= equip_rune_by_id(snapshot, request, target_uid, rid);
        }
    }
    changed
}

fn apply_artifact_equip_command(
    snapshot: &mut Value,
    command: &str,
    request: &Value,
    response: &Value,
) -> bool {
    let has_response_payload = response.get("unit_info").is_some_and(|v| !v.is_null())
        || response.get("unit").is_some_and(|v| !v.is_null())
        || response.get("target_unit").is_some_and(|v| !v.is_null())
        || response.get("unit_list").is_some_and(|v| !v.is_null())
        || response.get("artifact").is_some_and(|v| !v.is_null())
        || response.get("artifacts").is_some_and(|v| !v.is_null())
        || response
            .get("artifact_equip_list")
            .is_some_and(|v| !v.is_null());

    if has_response_payload {
        let mut changed = apply_unit_delta_fields(snapshot, response);
        if let Some(artifact) = response.get("artifact") {
            changed |= reconcile_artifact(snapshot, artifact);
        }
        changed |= reconcile_artifact_collection(snapshot, response.get("artifacts"));
        changed |= reconcile_artifact_collection(snapshot, response.get("artifact_equip_list"));
        return changed;
    }

    if matches!(command, "UnequipArtifact" | "UnequipArtifactList") {
        let ids = collect_request_ids(
            request,
            &["artifact_id_list", "rid_list", "rid", "artifact_id"],
            &["rid", "artifact_id"],
        );
        let mut changed = false;
        for id in ids {
            changed |= unequip_artifact_by_id(snapshot, id);
        }
        return changed;
    }

    let mut changed = false;
    if let Some(target_uid) = request.get("unit_id").and_then(Value::as_i64) {
        let equip_ids = collect_request_ids(
            request,
            &["artifact_id_list", "rid_list", "rid", "artifact_id"],
            &["rid", "artifact_id"],
        );
        for aid in equip_ids {
            changed |= equip_artifact_by_id(snapshot, target_uid, aid);
        }
    }
    changed
}

fn apply_awaken_update(snapshot: &mut Value, response: &Value) -> bool {
    let mut mutated = apply_unit_delta_fields(snapshot, response);
    mutated |= apply_changed_item_list(snapshot, response);
    mutated
}

fn apply_unit_consume_and_upgrade(snapshot: &mut Value, request: &Value, response: &Value) -> bool {
    let mut consumed_ids = collect_request_ids(
        request,
        &[
            "source_list",
            "del_unit_id_list",
            "sacrificed_unit_ids",
            "material_unit_id_list",
        ],
        &["source_id", "unit_id"],
    );
    consumed_ids.extend(collect_request_ids(
        response,
        &["del_unit_id_list", "deleted_unit_id_list"],
        &["unit_id"],
    ));

    let mut changed = remove_units(snapshot, &consumed_ids);
    changed |= apply_unit_delta_fields(snapshot, response);
    changed |= apply_changed_item_list(snapshot, response);
    if let Some(delta) = response.get("unit_storage_list") {
        changed |= patch_unit_storage_delta(snapshot, delta);
    }
    changed
}

fn apply_unit_building_moves(snapshot: &mut Value, request: &Value, response: &Value) -> bool {
    let mut changed = apply_unit_delta_fields(snapshot, response);
    if let Some(delta) = response.get("unit_storage_list") {
        changed |= patch_unit_storage_delta(snapshot, delta);
    }
    let deleted = collect_request_ids(
        response,
        &["del_unit_id_list", "deleted_unit_id_list"],
        &["unit_id"],
    );
    changed |= remove_units(snapshot, &deleted);

    let mut moves: Vec<(i64, i64)> = Vec::new();
    if let Some(list) = request.get("move_list").and_then(Value::as_array) {
        for item in list {
            let uid = item.get("unit_id").and_then(Value::as_i64);
            let bid = item
                .get("building_id")
                .or_else(|| item.get("dest_building_id"))
                .and_then(Value::as_i64);
            if let (Some(u), Some(b)) = (uid, bid) {
                moves.push((u, b));
            }
        }
    }
    if let (Some(u), Some(b)) = (
        request.get("unit_id").and_then(Value::as_i64),
        request
            .get("building_id")
            .or_else(|| request.get("dest_building_id"))
            .and_then(Value::as_i64),
    ) {
        moves.push((u, b));
    }

    if !moves.is_empty() {
        if let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) {
            for (target_uid, building_id) in moves {
                if let Some(unit) = units
                    .iter_mut()
                    .find(|unit| unit_id(unit) == Some(target_uid))
                {
                    if unit.get("building_id").and_then(Value::as_i64) != Some(building_id) {
                        if let Some(obj) = unit.as_object_mut() {
                            obj.insert("building_id".to_string(), Value::from(building_id));
                            changed = true;
                        }
                    }
                }
            }
        }
    }

    changed
}

fn apply_storage_command(snapshot: &mut Value, command: &str, response: &Value) -> bool {
    let mut changed = false;
    if let Some(storage) = response
        .get("unit_storage_list")
        .or_else(|| response.pointer("/GetUnitStorageList/unit_storage_list"))
    {
        if matches!(command, "getUnitStorageList" | "GetWizardDataPart1") {
            changed |= merge_unit_storage(snapshot, storage);
        } else {
            changed |= patch_unit_storage_delta(snapshot, storage);
        }
    }
    changed |= apply_unit_delta_fields(snapshot, response);
    let deleted = collect_request_ids(
        response,
        &["del_unit_id_list", "deleted_unit_id_list"],
        &["unit_id"],
    );
    changed |= remove_units(snapshot, &deleted);
    changed
}

fn apply_generic_delta(snapshot: &mut Value, response: &Value) -> bool {
    let mut changed = apply_changed_item_list(snapshot, response);
    changed |= apply_reward_payload(snapshot, response);
    changed |= apply_single_unit_delta_fields(snapshot, response);
    if let Some(rune) = response.get("rune") {
        changed |= reconcile_rune(snapshot, rune);
    }
    changed |= reconcile_rune_collection(snapshot, response.get("runes"));
    changed |= reconcile_rune_collection(snapshot, response.get("rune_list"));
    if let Some(artifact) = response.get("artifact") {
        changed |= reconcile_artifact(snapshot, artifact);
    }
    changed |= reconcile_artifact_collection(snapshot, response.get("artifacts"));
    changed |= reconcile_artifact_collection(snapshot, response.get("artifact_list"));
    if let Some(storage) = response.get("unit_storage_list") {
        changed |= patch_unit_storage_delta(snapshot, storage);
    }
    let deleted = collect_request_ids(
        response,
        &["del_unit_id_list", "deleted_unit_id_list"],
        &["unit_id"],
    );
    changed |= remove_units(snapshot, &deleted);

    if let Some(wizard_info) = response.get("wizard_info") {
        if has_substantive_wizard_change(snapshot, wizard_info) {
            changed = true;
        }
    }
    changed
}

fn apply_unit_delta_fields(snapshot: &mut Value, response: &Value) -> bool {
    let mut changed = apply_single_unit_delta_fields(snapshot, response);
    changed |= apply_unit_list(snapshot, response.get("unit_list"));
    changed
}

fn apply_single_unit_delta_fields(snapshot: &mut Value, response: &Value) -> bool {
    let mut changed = false;
    for key in ["target_unit", "unit_info", "unit"] {
        if let Some(unit) = response.get(key).filter(|v| v.is_object()) {
            changed |= upsert_unit(snapshot, unit);
        }
    }
    changed
}

fn apply_unit_list(snapshot: &mut Value, list: Option<&Value>) -> bool {
    let Some(units) = list.and_then(Value::as_array) else {
        return false;
    };
    let mut changed = false;
    for unit in units {
        changed |= upsert_unit(snapshot, unit);
    }
    changed
}

fn apply_changed_item_list(snapshot: &mut Value, response: &Value) -> bool {
    let Some(items) = response.get("changed_item_list").and_then(Value::as_array) else {
        return false;
    };
    let mut changed = false;
    for item in items {
        let item_type = item.get("type").and_then(Value::as_i64).or_else(|| {
            item.pointer("/view/item_master_type")
                .and_then(Value::as_i64)
        });
        let Some(info) = item.get("info").filter(|v| v.is_object()) else {
            continue;
        };
        match item_type {
            Some(1) => changed |= upsert_unit(snapshot, info),
            Some(8) => changed |= reconcile_rune(snapshot, info),
            Some(73) => changed |= reconcile_artifact(snapshot, info),
            _ => {}
        }
    }
    changed
}

fn apply_reward_payload(snapshot: &mut Value, response: &Value) -> bool {
    let mut changed = false;
    for container in [response.get("reward"), response.pointer("/reward/crate")]
        .into_iter()
        .flatten()
    {
        if let Some(rune) = container.get("rune") {
            changed |= reconcile_rune(snapshot, rune);
        }
        changed |= reconcile_rune_collection(snapshot, container.get("runes"));
        if let Some(artifact) = container.get("artifact") {
            changed |= reconcile_artifact(snapshot, artifact);
        }
        changed |= reconcile_artifact_collection(snapshot, container.get("artifacts"));
        for key in ["unit", "unit_info"] {
            if let Some(unit) = container.get(key).filter(|v| v.is_object()) {
                changed |= upsert_unit(snapshot, unit);
            }
        }
        changed |= apply_unit_list(snapshot, container.get("unit_list"));
    }
    changed
}

fn snapshot_wizard_id(snapshot: &Value) -> Option<i64> {
    snapshot
        .pointer("/wizard_info/wizard_id")
        .and_then(Value::as_i64)
        .filter(|&id| id > 0)
}

fn belongs_to_snapshot_wizard(snapshot: &Value, entity: &Value) -> bool {
    let Some(snap_wid) = snapshot_wizard_id(snapshot) else {
        return true;
    };
    let Some(ent_wid) = entity
        .get("wizard_id")
        .and_then(Value::as_i64)
        .filter(|&id| id > 0)
    else {
        return true;
    };
    snap_wid == ent_wid
}

fn has_substantive_wizard_change(snapshot: &Value, wizard_info: &Value) -> bool {
    if !wizard_info.is_object() || !belongs_to_snapshot_wizard(snapshot, wizard_info) {
        return false;
    }
    const SUBSTANTIVE_KEYS: &[&str] = &[
        "wizard_mana",
        "wizard_crystal",
        "wizard_crystal_paid",
        "wizard_level",
        "experience",
        "unit_slots",
        "wizard_name",
    ];
    let cur = snapshot.get("wizard_info");
    for key in SUBSTANTIVE_KEYS {
        if let Some(new_val) = wizard_info.get(*key) {
            if cur.and_then(|c| c.get(*key)) != Some(new_val) {
                return true;
            }
        }
    }
    false
}

fn merge_metadata(snapshot: &mut Value, response: &Value) {
    if let Some(new_wi) = response.get("wizard_info").filter(|v| v.is_object()) {
        if belongs_to_snapshot_wizard(snapshot, new_wi) {
            if let Some(snap_obj) = snapshot.as_object_mut() {
                let entry = snap_obj
                    .entry("wizard_info".to_string())
                    .or_insert_with(|| Value::Object(serde_json::Map::new()));
                if let (Some(cur_map), Some(new_map)) = (entry.as_object_mut(), new_wi.as_object())
                {
                    for (k, v) in new_map {
                        cur_map.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }
    if let Some(snap_obj) = snapshot.as_object_mut() {
        for ts_key in ["tvalue", "tvaluelocal"] {
            if let Some(val) = response.get(ts_key).filter(|v| !v.is_null()) {
                snap_obj.insert(ts_key.to_string(), val.clone());
            }
        }
    }
}

fn rune_id(value: &Value) -> Option<i64> {
    value.get("rune_id").and_then(Value::as_i64)
}

fn artifact_id(value: &Value) -> Option<i64> {
    value.get("rid").and_then(Value::as_i64)
}

fn unit_id(value: &Value) -> Option<i64> {
    value.get("unit_id").and_then(Value::as_i64)
}

fn collect_request_ids(value: &Value, fields: &[&str], nested_keys: &[&str]) -> HashSet<i64> {
    let mut ids = HashSet::new();
    for field in fields {
        ids.extend(extract_id_set(value.get(*field), nested_keys));
    }
    ids
}

fn extract_id_set(value: Option<&Value>, nested_keys: &[&str]) -> HashSet<i64> {
    let mut ids = HashSet::new();
    let Some(val) = value else {
        return ids;
    };
    if let Some(id) = val.as_i64() {
        ids.insert(id);
        return ids;
    }
    if let Some(arr) = val.as_array() {
        for item in arr {
            if let Some(id) = item.as_i64() {
                ids.insert(id);
            } else if let Some(obj) = item.as_object() {
                for key in nested_keys {
                    if let Some(id) = obj.get(*key).and_then(Value::as_i64) {
                        ids.insert(id);
                        break;
                    }
                }
            }
        }
    }
    ids
}

fn reconcile_rune_collection(snapshot: &mut Value, collection: Option<&Value>) -> bool {
    let Some(val) = collection else {
        return false;
    };
    if let Some(arr) = val.as_array() {
        let mut changed = false;
        for rune in arr {
            changed |= reconcile_rune(snapshot, rune);
        }
        return changed;
    }
    if val.is_object() {
        return reconcile_rune(snapshot, val);
    }
    false
}

fn reconcile_artifact_collection(snapshot: &mut Value, collection: Option<&Value>) -> bool {
    let Some(val) = collection else {
        return false;
    };
    if let Some(arr) = val.as_array() {
        let mut changed = false;
        for artifact in arr {
            changed |= reconcile_artifact(snapshot, artifact);
        }
        return changed;
    }
    if val.is_object() {
        return reconcile_artifact(snapshot, val);
    }
    false
}

fn reconcile_rune(snapshot: &mut Value, rune: &Value) -> bool {
    if !belongs_to_snapshot_wizard(snapshot, rune) {
        return false;
    }
    let Some(id) = rune_id(rune) else {
        return false;
    };
    match rune.get("occupied_id").and_then(Value::as_i64) {
        Some(0) => {
            let mut changed = remove_item_from_all_units(snapshot, "runes", "rune_id", id);
            changed |= upsert_inventory_item(snapshot, "runes", "rune_id", rune);
            changed
        }
        Some(target_uid) if unit_exists_in_snapshot(snapshot, target_uid) => {
            let mut changed = remove_item_from_inventory(snapshot, "runes", "rune_id", id);
            changed |= remove_item_from_other_units(snapshot, "runes", "rune_id", id, target_uid);

            let slot = rune.get("slot_no").and_then(Value::as_i64);
            let mut displaced = Vec::new();
            let mut updated_unit = false;

            if let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) {
                if let Some(unit) = units.iter_mut().find(|u| unit_id(u) == Some(target_uid)) {
                    ensure_array_field(unit, "runes");
                    if let Some(runes) = unit.get_mut("runes").and_then(Value::as_array_mut) {
                        if let Some(slot_no) = slot {
                            runes.retain(|existing| {
                                let same_id = rune_id(existing) == Some(id);
                                let same_slot = existing.get("slot_no").and_then(Value::as_i64)
                                    == Some(slot_no);
                                if same_slot && !same_id {
                                    displaced.push(existing.clone());
                                    false
                                } else {
                                    true
                                }
                            });
                        }
                        if let Some(existing) = runes.iter_mut().find(|r| rune_id(r) == Some(id)) {
                            if existing != rune {
                                *existing = rune.clone();
                                updated_unit = true;
                            }
                        } else {
                            runes.push(rune.clone());
                            updated_unit = true;
                        }
                    }
                }
            }
            for mut old_rune in displaced {
                set_occupied_id(&mut old_rune, 0);
                upsert_inventory_item(snapshot, "runes", "rune_id", &old_rune);
                changed = true;
            }
            changed || updated_unit
        }
        _ => upsert_rune(snapshot, rune),
    }
}

fn upsert_rune(snapshot: &mut Value, rune: &Value) -> bool {
    if !belongs_to_snapshot_wizard(snapshot, rune) {
        return false;
    }
    upsert_gear_in_place(snapshot, "runes", "rune_id", rune)
}

fn reconcile_artifact(snapshot: &mut Value, artifact: &Value) -> bool {
    if !belongs_to_snapshot_wizard(snapshot, artifact) {
        return false;
    }
    let Some(id) = artifact_id(artifact) else {
        return false;
    };
    match artifact.get("occupied_id").and_then(Value::as_i64) {
        Some(0) => {
            let mut changed = remove_item_from_all_units(snapshot, "artifacts", "rid", id);
            changed |= upsert_inventory_item(snapshot, "artifacts", "rid", artifact);
            changed
        }
        Some(target_uid) if unit_exists_in_snapshot(snapshot, target_uid) => {
            let mut changed = remove_item_from_inventory(snapshot, "artifacts", "rid", id);
            changed |= remove_item_from_other_units(snapshot, "artifacts", "rid", id, target_uid);

            let art_type = artifact.get("type").and_then(Value::as_i64);
            let mut displaced = Vec::new();
            let mut updated_unit = false;

            if let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) {
                if let Some(unit) = units.iter_mut().find(|u| unit_id(u) == Some(target_uid)) {
                    ensure_array_field(unit, "artifacts");
                    if let Some(arts) = unit.get_mut("artifacts").and_then(Value::as_array_mut) {
                        if let Some(t) = art_type {
                            arts.retain(|existing| {
                                let same_id = artifact_id(existing) == Some(id);
                                let same_type =
                                    existing.get("type").and_then(Value::as_i64) == Some(t);
                                if same_type && !same_id {
                                    displaced.push(existing.clone());
                                    false
                                } else {
                                    true
                                }
                            });
                        }
                        if let Some(existing) = arts.iter_mut().find(|a| artifact_id(a) == Some(id))
                        {
                            if existing != artifact {
                                *existing = artifact.clone();
                                updated_unit = true;
                            }
                        } else {
                            arts.push(artifact.clone());
                            updated_unit = true;
                        }
                    }
                }
            }
            for mut old_art in displaced {
                set_occupied_id(&mut old_art, 0);
                upsert_inventory_item(snapshot, "artifacts", "rid", &old_art);
                changed = true;
            }
            changed || updated_unit
        }
        _ => upsert_gear_in_place(snapshot, "artifacts", "rid", artifact),
    }
}

fn upsert_gear_in_place(snapshot: &mut Value, field_key: &str, id_key: &str, item: &Value) -> bool {
    let Some(id) = item.get(id_key).and_then(Value::as_i64) else {
        return false;
    };

    if let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) {
        for unit in units {
            let owner = unit_id(unit);
            if let Some(items) = unit.get_mut(field_key).and_then(Value::as_array_mut) {
                for existing in items.iter_mut() {
                    if existing.get(id_key).and_then(Value::as_i64) == Some(id) {
                        let mut updated = item.clone();
                        if let Some(owner) = owner {
                            set_occupied_id(&mut updated, owner);
                        }
                        if existing != &updated {
                            *existing = updated;
                            return true;
                        }
                        return false;
                    }
                }
            }
        }
    }

    upsert_inventory_item(snapshot, field_key, id_key, item)
}

fn upsert_inventory_item(snapshot: &mut Value, inv_key: &str, id_key: &str, item: &Value) -> bool {
    let Some(id) = item.get(id_key).and_then(Value::as_i64) else {
        return false;
    };
    let Some(object) = snapshot.as_object_mut() else {
        return false;
    };
    if !object.contains_key(inv_key) {
        object.insert(inv_key.to_string(), Value::Array(Vec::new()));
    }
    let Some(inventory) = object.get_mut(inv_key).and_then(Value::as_array_mut) else {
        return false;
    };

    for existing in inventory.iter_mut() {
        if existing.get(id_key).and_then(Value::as_i64) == Some(id) {
            if existing != item {
                *existing = item.clone();
                return true;
            }
            return false;
        }
    }
    inventory.push(item.clone());
    true
}

fn remove_runes(snapshot: &mut Value, ids: &HashSet<i64>) -> bool {
    remove_items(snapshot, "runes", "rune_id", ids)
}

fn remove_artifacts(snapshot: &mut Value, ids: &HashSet<i64>) -> bool {
    remove_items(snapshot, "artifacts", "rid", ids)
}

fn remove_items(snapshot: &mut Value, field_key: &str, id_key: &str, ids: &HashSet<i64>) -> bool {
    if ids.is_empty() {
        return false;
    }
    let mut changed = false;

    if let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) {
        for unit in units {
            if let Some(items) = unit.get_mut(field_key).and_then(Value::as_array_mut) {
                let before = items.len();
                items.retain(|item| {
                    item.get(id_key)
                        .and_then(Value::as_i64)
                        .is_none_or(|id| !ids.contains(&id))
                });
                changed |= items.len() != before;
            }
        }
    }
    if let Some(inventory) = snapshot.get_mut(field_key).and_then(Value::as_array_mut) {
        let before = inventory.len();
        inventory.retain(|item| {
            item.get(id_key)
                .and_then(Value::as_i64)
                .is_none_or(|id| !ids.contains(&id))
        });
        changed |= inventory.len() != before;
    }
    changed
}

fn upsert_unit(snapshot: &mut Value, unit: &Value) -> bool {
    if !belongs_to_snapshot_wizard(snapshot, unit) {
        return false;
    }
    let Some(id) = unit_id(unit) else {
        return false;
    };
    let has_runes = unit.get("runes").is_some_and(Value::is_array);
    let has_artifacts = unit.get("artifacts").is_some_and(Value::is_array);

    let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) else {
        return false;
    };
    let Some(index) = units
        .iter()
        .position(|existing| unit_id(existing) == Some(id))
    else {
        let mut new_unit = unit.clone();
        set_new_unit_occupancy(&mut new_unit, id);
        let new_rune_ids = item_ids_on_unit(&new_unit, "runes", "rune_id");
        let new_art_ids = item_ids_on_unit(&new_unit, "artifacts", "rid");
        units.push(new_unit);
        remove_ids_from_inventory(snapshot, "runes", "rune_id", &new_rune_ids);
        remove_ids_from_inventory(snapshot, "artifacts", "rid", &new_art_ids);
        return true;
    };

    let old_unit = units[index].clone();
    let mut merged = old_unit.clone();
    if let (Some(merged_object), Some(update_object)) = (merged.as_object_mut(), unit.as_object()) {
        for (key, value) in update_object {
            merged_object.insert(key.clone(), value.clone());
        }
    }
    set_new_unit_occupancy(&mut merged, id);
    if merged == old_unit {
        return false;
    }

    units[index] = merged.clone();

    if has_runes {
        reconcile_unit_gear_diff(snapshot, &old_unit, &merged, "runes", "rune_id");
    }
    if has_artifacts {
        reconcile_unit_gear_diff(snapshot, &old_unit, &merged, "artifacts", "rid");
    }
    true
}

fn reconcile_unit_gear_diff(
    snapshot: &mut Value,
    old_unit: &Value,
    new_unit: &Value,
    field_key: &str,
    id_key: &str,
) {
    let old_items = old_unit
        .get(field_key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let new_ids = item_ids_on_unit(new_unit, field_key, id_key);

    for mut old_item in old_items {
        let Some(old_id) = old_item.get(id_key).and_then(Value::as_i64) else {
            continue;
        };
        if !new_ids.contains(&old_id) {
            set_occupied_id(&mut old_item, 0);
            upsert_inventory_item(snapshot, field_key, id_key, &old_item);
        }
    }
    remove_ids_from_inventory(snapshot, field_key, id_key, &new_ids);
}

fn remove_units(snapshot: &mut Value, ids: &HashSet<i64>) -> bool {
    if ids.is_empty() {
        return false;
    }
    let mut returned_runes = Vec::new();
    let mut returned_artifacts = Vec::new();
    let removed_any;

    {
        let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) else {
            return false;
        };
        let before = units.len();
        units.retain(|unit| {
            let keep = unit_id(unit).is_none_or(|id| !ids.contains(&id));
            if !keep {
                if let Some(arr) = unit.get("runes").and_then(Value::as_array) {
                    returned_runes.extend(arr.iter().cloned());
                }
                if let Some(arr) = unit.get("artifacts").and_then(Value::as_array) {
                    returned_artifacts.extend(arr.iter().cloned());
                }
            }
            keep
        });
        removed_any = units.len() != before;
    }

    for mut r in returned_runes {
        set_occupied_id(&mut r, 0);
        upsert_inventory_item(snapshot, "runes", "rune_id", &r);
    }
    for mut a in returned_artifacts {
        set_occupied_id(&mut a, 0);
        upsert_inventory_item(snapshot, "artifacts", "rid", &a);
    }
    removed_any
}

fn equip_rune_by_id(
    snapshot: &mut Value,
    request: &Value,
    target_unit_id: i64,
    target_rune_id: i64,
) -> bool {
    if !unit_exists_in_snapshot(snapshot, target_unit_id) {
        return false;
    }
    let Some(mut rune) = take_item(snapshot, "runes", "rune_id", target_rune_id) else {
        return false;
    };
    set_occupied_id(&mut rune, target_unit_id);
    if let Some(slot) = request.get("slot_no").and_then(Value::as_i64) {
        if let Some(object) = rune.as_object_mut() {
            object.insert("slot_no".to_string(), Value::from(slot));
        }
    }
    let slot = rune.get("slot_no").and_then(Value::as_i64);
    let mut displaced = Vec::new();
    {
        let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) else {
            return false;
        };
        let Some(unit) = units
            .iter_mut()
            .find(|unit| unit_id(unit) == Some(target_unit_id))
        else {
            return false;
        };
        ensure_array_field(unit, "runes");
        let Some(runes) = unit.get_mut("runes").and_then(Value::as_array_mut) else {
            return false;
        };
        if let Some(slot) = slot {
            runes.retain(|existing| {
                let keep = existing.get("slot_no").and_then(Value::as_i64) != Some(slot)
                    || rune_id(existing) == Some(target_rune_id);
                if !keep {
                    displaced.push(existing.clone());
                }
                keep
            });
        }
        runes.push(rune);
    }
    for mut old_rune in displaced {
        set_occupied_id(&mut old_rune, 0);
        upsert_inventory_item(snapshot, "runes", "rune_id", &old_rune);
    }
    true
}

fn equip_artifact_by_id(snapshot: &mut Value, target_unit_id: i64, target_rid: i64) -> bool {
    if !unit_exists_in_snapshot(snapshot, target_unit_id) {
        return false;
    }
    let Some(mut artifact) = take_item(snapshot, "artifacts", "rid", target_rid) else {
        return false;
    };
    set_occupied_id(&mut artifact, target_unit_id);
    let art_type = artifact.get("type").and_then(Value::as_i64);
    let mut displaced = Vec::new();
    {
        let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) else {
            return false;
        };
        let Some(unit) = units
            .iter_mut()
            .find(|unit| unit_id(unit) == Some(target_unit_id))
        else {
            return false;
        };
        ensure_array_field(unit, "artifacts");
        let Some(arts) = unit.get_mut("artifacts").and_then(Value::as_array_mut) else {
            return false;
        };
        if let Some(t) = art_type {
            arts.retain(|existing| {
                let keep = existing.get("type").and_then(Value::as_i64) != Some(t)
                    || artifact_id(existing) == Some(target_rid);
                if !keep {
                    displaced.push(existing.clone());
                }
                keep
            });
        }
        arts.push(artifact);
    }
    for mut old_art in displaced {
        set_occupied_id(&mut old_art, 0);
        upsert_inventory_item(snapshot, "artifacts", "rid", &old_art);
    }
    true
}

fn unequip_rune_by_id(snapshot: &mut Value, id: i64) -> bool {
    let Some(mut rune) = take_item(snapshot, "runes", "rune_id", id) else {
        return false;
    };
    set_occupied_id(&mut rune, 0);
    upsert_inventory_item(snapshot, "runes", "rune_id", &rune)
}

fn unequip_artifact_by_id(snapshot: &mut Value, id: i64) -> bool {
    let Some(mut artifact) = take_item(snapshot, "artifacts", "rid", id) else {
        return false;
    };
    set_occupied_id(&mut artifact, 0);
    upsert_inventory_item(snapshot, "artifacts", "rid", &artifact)
}

fn take_item(snapshot: &mut Value, field_key: &str, id_key: &str, id: i64) -> Option<Value> {
    if let Some(inventory) = snapshot.get_mut(field_key).and_then(Value::as_array_mut) {
        if let Some(index) = inventory
            .iter()
            .position(|item| item.get(id_key).and_then(Value::as_i64) == Some(id))
        {
            return Some(inventory.remove(index));
        }
    }
    let units = snapshot.get_mut("unit_list")?.as_array_mut()?;
    for unit in units {
        let Some(items) = unit.get_mut(field_key).and_then(Value::as_array_mut) else {
            continue;
        };
        if let Some(index) = items
            .iter()
            .position(|item| item.get(id_key).and_then(Value::as_i64) == Some(id))
        {
            return Some(items.remove(index));
        }
    }
    None
}

fn unit_exists_in_snapshot(snapshot: &Value, target_uid: i64) -> bool {
    snapshot
        .get("unit_list")
        .and_then(Value::as_array)
        .is_some_and(|units| units.iter().any(|u| unit_id(u) == Some(target_uid)))
}

fn ensure_array_field(unit: &mut Value, field_key: &str) {
    if !unit
        .as_object()
        .is_some_and(|object| object.contains_key(field_key))
    {
        if let Some(object) = unit.as_object_mut() {
            object.insert(field_key.to_string(), Value::Array(Vec::new()));
        }
    }
}

fn set_occupied_id(item: &mut Value, owner_id: i64) {
    if let Some(object) = item.as_object_mut() {
        object.insert("occupied_id".to_string(), Value::from(owner_id));
    }
}

fn item_ids_on_unit(unit: &Value, field_key: &str, id_key: &str) -> HashSet<i64> {
    unit.get(field_key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get(id_key).and_then(Value::as_i64))
                .collect()
        })
        .unwrap_or_default()
}

fn set_new_unit_occupancy(unit: &mut Value, id: i64) {
    for field_key in ["runes", "artifacts"] {
        if let Some(items) = unit.get_mut(field_key).and_then(Value::as_array_mut) {
            for item in items {
                set_occupied_id(item, id);
            }
        }
    }
}

fn remove_ids_from_inventory(
    snapshot: &mut Value,
    inv_key: &str,
    id_key: &str,
    ids: &HashSet<i64>,
) {
    if ids.is_empty() {
        return;
    }
    if let Some(inventory) = snapshot.get_mut(inv_key).and_then(Value::as_array_mut) {
        inventory.retain(|item| {
            item.get(id_key)
                .and_then(Value::as_i64)
                .is_none_or(|id| !ids.contains(&id))
        });
    }
}

fn remove_item_from_inventory(snapshot: &mut Value, inv_key: &str, id_key: &str, id: i64) -> bool {
    let Some(inventory) = snapshot.get_mut(inv_key).and_then(Value::as_array_mut) else {
        return false;
    };
    let before = inventory.len();
    inventory.retain(|item| item.get(id_key).and_then(Value::as_i64) != Some(id));
    inventory.len() != before
}

fn remove_item_from_all_units(
    snapshot: &mut Value,
    field_key: &str,
    id_key: &str,
    id: i64,
) -> bool {
    let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for unit in units {
        if let Some(items) = unit.get_mut(field_key).and_then(Value::as_array_mut) {
            let before = items.len();
            items.retain(|item| item.get(id_key).and_then(Value::as_i64) != Some(id));
            changed |= items.len() != before;
        }
    }
    changed
}

fn remove_item_from_other_units(
    snapshot: &mut Value,
    field_key: &str,
    id_key: &str,
    id: i64,
    keep_unit_id: i64,
) -> bool {
    let Some(units) = snapshot.get_mut("unit_list").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for unit in units {
        if unit_id(unit) == Some(keep_unit_id) {
            continue;
        }
        if let Some(items) = unit.get_mut(field_key).and_then(Value::as_array_mut) {
            let before = items.len();
            items.retain(|item| item.get(id_key).and_then(Value::as_i64) != Some(id));
            changed |= items.len() != before;
        }
    }
    changed
}

fn merge_unit_storage(snapshot: &mut Value, storage: &Value) -> bool {
    let Some(object) = snapshot.as_object_mut() else {
        return false;
    };
    if object.get("unit_storage_list") == Some(storage) {
        return false;
    }
    object.insert("unit_storage_list".to_string(), storage.clone());
    true
}

fn patch_unit_storage_delta(snapshot: &mut Value, delta: &Value) -> bool {
    let Some(delta_arr) = delta.as_array() else {
        return false;
    };
    if delta_arr.is_empty() {
        return false;
    }

    let Some(snap_obj) = snapshot.as_object_mut() else {
        return false;
    };
    if !snap_obj.contains_key("unit_storage_list") {
        let has_positive = delta_arr.iter().any(|item| {
            item.get("unit_master_id").and_then(Value::as_i64).is_some()
                && item.get("quantity").and_then(Value::as_i64).unwrap_or(0) > 0
        });
        if !has_positive {
            return false;
        }
        snap_obj.insert("unit_storage_list".to_string(), Value::Array(Vec::new()));
    }

    let Some(existing) = snap_obj
        .get_mut("unit_storage_list")
        .and_then(Value::as_array_mut)
    else {
        return false;
    };
    if existing.first().is_some_and(Value::is_array) {
        return false;
    }

    let mut changed = false;
    for item in delta_arr {
        let Some(mid) = item.get("unit_master_id").and_then(Value::as_i64) else {
            continue;
        };
        let qty = item.get("quantity").and_then(Value::as_i64).unwrap_or(0);
        if let Some(pos) = existing
            .iter()
            .position(|entry| entry.get("unit_master_id").and_then(Value::as_i64) == Some(mid))
        {
            if qty <= 0 {
                existing.remove(pos);
                changed = true;
            } else if let Some(entry_obj) = existing[pos].as_object_mut() {
                if entry_obj.get("quantity").and_then(Value::as_i64) != Some(qty) {
                    entry_obj.insert("quantity".to_string(), Value::from(qty));
                    changed = true;
                }
                if let Some(cls) = item.get("class").filter(|v| !v.is_null()) {
                    if entry_obj.get("class") != Some(cls) {
                        entry_obj.insert("class".to_string(), cls.clone());
                        changed = true;
                    }
                }
            }
        } else if qty > 0 {
            existing.push(item.clone());
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::apply_live_update;
    use serde_json::json;

    #[test]
    fn dimension_arena_payloads_are_preserved_separately() {
        let mut snapshot = json!({
            "wizard_info": { "wizard_id": 1, "wizard_name": "tester" },
            "unit_list": [],
            "runes": []
        });
        let request = json!({ "command": "dimensionarena_getSeasonInfo" });
        let response = json!({
            "command": "dimensionarena_getSeasonInfo",
            "ret_code": 0,
            "season_info": { "season_id": 2 },
            "dimension_arena_user_info": { "dimension_arena_scroll": 3 }
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(
            snapshot["dimension_arena"]["commands"]["dimensionarena_getSeasonInfo"]["response"]
                ["season_info"]["season_id"],
            2
        );
        assert_eq!(
            snapshot["dimension_arena_user_info"]["dimension_arena_scroll"],
            3
        );
        assert_eq!(snapshot["unit_list"], json!([]));
        assert_eq!(snapshot["runes"], json!([]));
    }

    #[test]
    fn upgrades_replace_matching_equipped_rune() {
        let mut snapshot = json!({
            "wizard_info": { "wizard_id": 1, "wizard_name": "tester" },
            "unit_list": [
                { "unit_id": 100, "runes": [{ "rune_id": 10, "slot_no": 1, "upgrade_curr": 12 }] }
            ],
            "runes": [
                { "rune_id": 20, "slot_no": 2, "upgrade_curr": 12 }
            ]
        });
        let request = json!({ "command": "UpgradeRune_v2", "rune_id": 10 });
        let response = json!({
            "command": "UpgradeRune_v2",
            "rune": { "rune_id": 10, "slot_no": 1, "upgrade_curr": 15, "sec_eff": [[8, 20, 0, 0]] }
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["unit_list"][0]["runes"][0]["upgrade_curr"], 15);
        assert_eq!(snapshot["unit_list"][0]["runes"][0]["sec_eff"][0][0], 8);
        assert_eq!(snapshot["runes"][0]["rune_id"], 20);
        assert_eq!(snapshot["runes"][0]["upgrade_curr"], 12);
    }

    #[test]
    fn selling_removes_runes_from_inventory_and_equipment() {
        let mut snapshot = json!({
            "unit_list": [
                { "unit_id": 100, "runes": [{ "rune_id": 10, "slot_no": 1 }] }
            ],
            "runes": [
                { "rune_id": 20, "slot_no": 2 }
            ]
        });
        let request = json!({ "command": "SellRune", "rune_id_list": [10, 20] });
        let response = json!({ "command": "SellRune", "ret_code": 0 });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["unit_list"][0]["runes"], json!([]));
        assert_eq!(snapshot["runes"], json!([]));
    }

    #[test]
    fn dungeon_rewards_are_added_to_inventory() {
        let mut snapshot = json!({ "unit_list": [], "runes": [] });
        let request = json!({ "command": "BattleDungeonResult_V2", "wizard_id": 1 });
        let response = json!({
            "command": "BattleDungeonResult_V2",
            "win_lose": 1,
            "changed_item_list": [
                { "type": 8, "info": { "rune_id": 30, "slot_no": 3, "set_id": 3, "upgrade_curr": 6 } }
            ]
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["runes"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["runes"][0]["rune_id"], 30);
    }

    #[test]
    fn dungeon_result_merges_unit_snapshot_and_reconciles_runes() {
        let mut snapshot = json!({
            "unit_list": [
                { "unit_id": 100, "unit_level": 1, "runes": [{ "rune_id": 10, "slot_no": 1, "occupied_id": 100 }] }
            ],
            "runes": [
                { "rune_id": 11, "slot_no": 1, "occupied_id": 0 }
            ]
        });
        let request = json!({ "command": "BattleDungeonResult_V2", "wizard_id": 1 });
        let response = json!({
            "command": "BattleDungeonResult_V2",
            "win_lose": 1,
            "unit_list": [
                { "unit_id": 100, "unit_level": 29, "runes": [{ "rune_id": 11, "slot_no": 1, "occupied_id": 100 }] }
            ],
            "changed_item_list": [
                { "type": 8, "info": { "rune_id": 30, "slot_no": 3, "set_id": 3, "upgrade_curr": 6 } }
            ]
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["unit_list"][0]["unit_level"], 29);
        assert_eq!(snapshot["unit_list"][0]["runes"][0]["rune_id"], 11);
        let inventory = snapshot["runes"].as_array().unwrap();
        assert!(inventory
            .iter()
            .any(|r| r["rune_id"] == 10 && r["occupied_id"] == 0));
        assert!(!inventory.iter().any(|r| r["rune_id"] == 11));
        assert!(inventory.iter().any(|r| r["rune_id"] == 30));
    }

    #[test]
    fn unit_equip_replaces_unit_runes_and_reconciles_inventory() {
        let mut snapshot = json!({
            "unit_list": [
                { "unit_id": 100, "unit_level": 40, "runes": [{ "rune_id": 10, "slot_no": 1, "occupied_id": 100 }] }
            ],
            "runes": [
                { "rune_id": 11, "slot_no": 1, "occupied_id": 0 }
            ]
        });
        let request = json!({ "command": "UpdateUnitEquip", "unit_id": 100 });
        let response = json!({
            "command": "UpdateUnitEquip",
            "unit_info": { "unit_id": 100, "runes": [{ "rune_id": 11, "slot_no": 1, "occupied_id": 100 }] }
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["unit_list"][0]["unit_level"], 40);
        assert_eq!(snapshot["unit_list"][0]["runes"][0]["rune_id"], 11);
        let inventory = snapshot["runes"].as_array().unwrap();
        assert_eq!(inventory.len(), 1);
        assert_eq!(inventory[0]["rune_id"], 10);
        assert_eq!(inventory[0]["occupied_id"], 0);
    }

    #[test]
    fn request_only_unit_equip_moves_rune_onto_unit() {
        let mut snapshot = json!({
            "unit_list": [{ "unit_id": 100, "runes": [] }],
            "runes": [{ "rune_id": 11, "slot_no": 1, "occupied_id": 0 }]
        });
        let request = json!({
            "command": "UpdateUnitEquip",
            "unit_id": 100,
            "rune_id": 11,
            "slot_no": 1
        });
        let response = json!({ "command": "UpdateUnitEquip", "ret_code": 0 });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["unit_list"][0]["runes"][0]["rune_id"], 11);
        assert_eq!(snapshot["unit_list"][0]["runes"][0]["occupied_id"], 100);
        assert_eq!(snapshot["runes"], json!([]));
    }

    #[test]
    fn shrine_data_is_merged_into_latest_snapshot() {
        let mut snapshot = json!({ "unit_list": [], "runes": [] });
        let request = json!({ "command": "getUnitStorageList", "wizard_id": 1 });
        let response = json!({
            "command": "getUnitStorageList",
            "unit_storage_list": [[{ "unit_master_id": 1, "quantity": 2 }]]
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["unit_storage_list"][0][0]["quantity"], 2);
    }

    #[test]
    fn unrelated_commands_do_not_change_snapshot() {
        let mut snapshot = json!({ "unit_list": [], "runes": [{ "rune_id": 1 }] });
        let before = snapshot.clone();
        let request = json!({ "command": "UpdateAlive", "wizard_id": 1 });
        let response = json!({ "command": "UpdateAlive", "ret_code": 0 });

        assert!(!apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot, before);
    }

    #[test]
    fn scenario_result_updates_unit_level_mana_and_tvalue() {
        let mut snapshot = json!({
            "wizard_info": { "wizard_id": 1, "wizard_mana": 1000 },
            "tvalue": 100,
            "unit_list": [
                { "unit_id": 100, "unit_level": 1, "con": 300, "runes": [] }
            ],
            "runes": []
        });
        let request = json!({ "command": "BattleScenarioResult", "wizard_id": 1 });
        let response = json!({
            "command": "BattleScenarioResult",
            "ret_code": 0,
            "win_lose": 1,
            "tvalue": 200,
            "wizard_info": { "wizard_id": 1, "wizard_mana": 2500 },
            "unit_list": [
                { "unit_id": 100, "wizard_id": 1, "unit_level": 18, "con": 420 }
            ]
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["unit_list"][0]["unit_level"], 18);
        assert_eq!(snapshot["unit_list"][0]["con"], 420);
        assert_eq!(snapshot["wizard_info"]["wizard_mana"], 2500);
        assert_eq!(snapshot["tvalue"], 200);
    }

    #[test]
    fn dimension_hole_result_v2_updates_units_drops_and_mana() {
        let mut snapshot = json!({
            "wizard_info": { "wizard_id": 1, "wizard_mana": 1000 },
            "unit_list": [
                { "unit_id": 100, "unit_level": 35, "awakening_info": [] }
            ],
            "runes": []
        });
        let request = json!({ "command": "BattleDimensionHoleDungeonResult_v2", "wizard_id": 1 });
        let response = json!({
            "command": "BattleDimensionHoleDungeonResult_v2",
            "ret_code": 0,
            "win_lose": 1,
            "wizard_info": { "wizard_id": 1, "wizard_mana": 5000 },
            "unit_list": [
                { "unit_id": 100, "wizard_id": 1, "unit_level": 36 }
            ],
            "changed_item_list": [
                { "type": 8, "info": { "rune_id": 40, "slot_no": 2, "set_id": 13, "occupied_id": 0 } }
            ]
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(snapshot["unit_list"][0]["unit_level"], 36);
        assert_eq!(snapshot["wizard_info"]["wizard_mana"], 5000);
        assert_eq!(snapshot["runes"][0]["rune_id"], 40);
    }

    #[test]
    fn batch_equip_rune_list_reconciles_units_and_occupied_id_changes() {
        let mut snapshot = json!({
            "unit_list": [
                { "unit_id": 100, "runes": [{ "rune_id": 10, "slot_no": 1, "occupied_id": 100 }] },
                { "unit_id": 200, "runes": [{ "rune_id": 11, "slot_no": 1, "occupied_id": 200 }] }
            ],
            "runes": [
                { "rune_id": 12, "slot_no": 1, "occupied_id": 0 }
            ]
        });
        let request = json!({ "command": "EquipRuneList", "unit_id": 100 });
        let response = json!({
            "command": "EquipRuneList",
            "ret_code": 0,
            "runes": [
                { "rune_id": 12, "slot_no": 1, "occupied_id": 100 },
                { "rune_id": 11, "slot_no": 1, "occupied_id": 0 }
            ]
        });

        assert!(apply_live_update(&mut snapshot, &request, &response));
        assert_eq!(
            snapshot["unit_list"][0]["runes"].as_array().unwrap().len(),
            1
        );
        assert_eq!(snapshot["unit_list"][0]["runes"][0]["rune_id"], 12);
        assert_eq!(snapshot["unit_list"][1]["runes"], json!([]));
        let inv = snapshot["runes"].as_array().unwrap();
        assert!(inv
            .iter()
            .any(|r| r["rune_id"] == 10 && r["occupied_id"] == 0));
        assert!(inv
            .iter()
            .any(|r| r["rune_id"] == 11 && r["occupied_id"] == 0));
        assert!(!inv.iter().any(|r| r["rune_id"] == 12));
    }

    #[test]
    fn artifact_drop_upgrade_equip_and_sell_lifecycle() {
        let mut snapshot = json!({
            "unit_list": [
                { "unit_id": 100, "artifacts": [{ "rid": 500, "type": 1, "level": 0, "occupied_id": 100 }] }
            ],
            "artifacts": []
        });

        // 1. Artifact drop via changed_item_list type 73
        let drop_req = json!({ "command": "BattleDungeonResult_V2" });
        let drop_resp = json!({
            "command": "BattleDungeonResult_V2",
            "ret_code": 0,
            "changed_item_list": [
                { "type": 73, "info": { "rid": 501, "type": 1, "level": 0, "occupied_id": 0 } }
            ]
        });
        assert!(apply_live_update(&mut snapshot, &drop_req, &drop_resp));
        assert_eq!(snapshot["artifacts"].as_array().unwrap().len(), 1);

        // 2. UpgradeArtifact updates inventory artifact in place
        let upg_req = json!({ "command": "UpgradeArtifact", "rid": 501 });
        let upg_resp = json!({
            "command": "UpgradeArtifact",
            "ret_code": 0,
            "artifact": { "rid": 501, "type": 1, "level": 15 }
        });
        assert!(apply_live_update(&mut snapshot, &upg_req, &upg_resp));
        assert_eq!(snapshot["artifacts"][0]["level"], 15);

        // 3. EquipArtifact swaps type-1 artifact and returns 500 to storage
        let eq_req = json!({ "command": "EquipArtifact", "unit_id": 100, "rid": 501 });
        let eq_resp = json!({ "command": "EquipArtifact", "ret_code": 0 });
        assert!(apply_live_update(&mut snapshot, &eq_req, &eq_resp));
        assert_eq!(
            snapshot["unit_list"][0]["artifacts"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(snapshot["unit_list"][0]["artifacts"][0]["rid"], 501);
        assert_eq!(snapshot["artifacts"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["artifacts"][0]["rid"], 500);
        assert_eq!(snapshot["artifacts"][0]["occupied_id"], 0);

        // 4. SellArtifact deletes 500 from inventory
        let sell_req = json!({ "command": "SellArtifact", "artifact_id_list": [500] });
        let sell_resp = json!({ "command": "SellArtifact", "ret_code": 0 });
        assert!(apply_live_update(&mut snapshot, &sell_req, &sell_resp));
        assert_eq!(snapshot["artifacts"], json!([]));
    }

    #[test]
    fn sacrifice_and_evolution_remove_fodder_and_update_target() {
        let mut snapshot = json!({
            "unit_list": [
                { "unit_id": 100, "class": 4, "unit_level": 30, "skills": [[1, 1]], "runes": [] },
                { "unit_id": 201, "class": 4, "runes": [{ "rune_id": 77, "slot_no": 1, "occupied_id": 201 }] },
                { "unit_id": 202, "class": 4, "runes": [] }
            ],
            "runes": []
        });
        let req = json!({
            "command": "SacrificeUnit",
            "target_id": 100,
            "source_list": [{ "source_id": 201 }, { "source_id": 202 }]
        });
        let resp = json!({
            "command": "SacrificeUnit",
            "ret_code": 0,
            "target_unit": { "unit_id": 100, "class": 5, "unit_level": 1, "skills": [[1, 2]] }
        });

        assert!(apply_live_update(&mut snapshot, &req, &resp));
        assert_eq!(snapshot["unit_list"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["unit_list"][0]["class"], 5);
        assert_eq!(snapshot["unit_list"][0]["skills"][0][1], 2);
        // Any rune on sacrificed unit is safely returned to inventory
        assert_eq!(snapshot["runes"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["runes"][0]["rune_id"], 77);
        assert_eq!(snapshot["runes"][0]["occupied_id"], 0);
    }

    #[test]
    fn summon_awaken_and_move_building_update_units() {
        let mut snapshot = json!({
            "wizard_info": { "wizard_id": 1 },
            "unit_list": [
                { "unit_id": 100, "unit_master_id": 16805, "building_id": 0 }
            ],
            "runes": []
        });

        // 1. SummonUnit adds newly summoned monster
        let sum_req = json!({ "command": "SummonUnit" });
        let sum_resp = json!({
            "command": "SummonUnit",
            "ret_code": 0,
            "unit_list": [
                { "unit_id": 300, "wizard_id": 1, "unit_master_id": 10101, "class": 3, "unit_level": 1 }
            ]
        });
        assert!(apply_live_update(&mut snapshot, &sum_req, &sum_resp));
        assert_eq!(snapshot["unit_list"].as_array().unwrap().len(), 2);

        // 2. SecondAwakenUnit updates master_id
        let awk_req = json!({ "command": "SecondAwakenUnit", "unit_id": 100 });
        let awk_resp = json!({
            "command": "SecondAwakenUnit",
            "ret_code": 0,
            "unit_info": { "unit_id": 100, "unit_master_id": 16835, "unit_level": 1 }
        });
        assert!(apply_live_update(&mut snapshot, &awk_req, &awk_resp));
        assert_eq!(snapshot["unit_list"][0]["unit_master_id"], 16835);

        // 3. MoveUnitBuilding via request move_list updates building_id
        let mov_req = json!({
            "command": "MoveUnitBuilding",
            "move_list": [{ "unit_id": 300, "dest_building_id": 5 }]
        });
        let mov_resp = json!({ "command": "MoveUnitBuilding", "ret_code": 0 });
        assert!(apply_live_update(&mut snapshot, &mov_req, &mov_resp));
        assert_eq!(snapshot["unit_list"][1]["building_id"], 5);
    }

    #[test]
    fn safety_guards_reject_errors_foreign_wizards_and_battle_start() {
        let mut snapshot = json!({
            "wizard_info": { "wizard_id": 1, "wizard_mana": 1000 },
            "unit_list": [{ "unit_id": 100, "unit_level": 40 }],
            "runes": []
        });
        let original = snapshot.clone();

        // Non-zero ret_code is ignored
        assert!(!apply_live_update(
            &mut snapshot,
            &json!({ "command": "SellRune", "rune_id_list": [1] }),
            &json!({ "command": "SellRune", "ret_code": 100 })
        ));
        assert_eq!(snapshot, original);

        // BattleDungeonStart is ignored even if it carries opponent/helper units
        assert!(!apply_live_update(
            &mut snapshot,
            &json!({ "command": "BattleDungeonStart" }),
            &json!({ "command": "BattleDungeonStart", "ret_code": 0, "unit_list": [{ "unit_id": 999 }] })
        ));
        assert_eq!(snapshot, original);

        // Foreign wizard unit is rejected
        assert!(!apply_live_update(
            &mut snapshot,
            &json!({ "command": "BattleDungeonResult_V2" }),
            &json!({
                "command": "BattleDungeonResult_V2",
                "ret_code": 0,
                "unit_list": [{ "unit_id": 999, "wizard_id": 2, "unit_level": 40 }]
            })
        ));
        assert_eq!(snapshot, original);
    }

    #[test]
    fn sacrifice_unit_v4_updates_target_and_patches_shrine_delta() {
        let mut snapshot = json!({
            "wizard_info": { "wizard_id": 1, "wizard_mana": 1000 },
            "unit_list": [
                { "unit_id": 100, "class": 6, "unit_level": 1, "skills": [[1901, 1]], "runes": [] }
            ],
            "unit_storage_list": [
                { "class": 2, "quantity": 10, "unit_master_id": 10902 },
                { "class": 2, "quantity": 2, "unit_master_id": 10901 },
                { "class": 3, "quantity": 7, "unit_master_id": 10501 }
            ],
            "runes": []
        });

        let req = json!({ "command": "SacrificeUnit_V4", "target_id": 100 });
        let resp = json!({
            "command": "SacrificeUnit_V4",
            "ret_code": 0,
            "tvalue": 1796700197,
            "wizard_info": { "wizard_id": 1, "wizard_mana": 2000 },
            "target_unit": {
                "unit_id": 100,
                "unit_level": 17,
                "skills": [[1901, 9]]
            },
            "unit_storage_list": [
                { "class": 2, "quantity": 4, "unit_master_id": 10902 },
                { "class": 2, "quantity": 0, "unit_master_id": 10901 }
            ]
        });

        assert!(apply_live_update(&mut snapshot, &req, &resp));
        assert_eq!(snapshot["unit_list"][0]["unit_level"], 17);
        assert_eq!(snapshot["unit_list"][0]["skills"][0][1], 9);
        assert_eq!(snapshot["wizard_info"]["wizard_mana"], 2000);
        assert_eq!(snapshot["tvalue"], 1796700197);

        let shrine = snapshot["unit_storage_list"].as_array().unwrap();
        assert_eq!(shrine.len(), 2);
        assert!(shrine
            .iter()
            .any(|e| e["unit_master_id"] == 10902 && e["quantity"] == 4));
        assert!(shrine
            .iter()
            .any(|e| e["unit_master_id"] == 10501 && e["quantity"] == 7));
        assert!(!shrine.iter().any(|e| e["unit_master_id"] == 10901));

        // Empty unit_storage_list array on a follow-up SacrificeUnit_V4 must not wipe existing shrine
        let resp_empty = json!({
            "command": "SacrificeUnit_V4",
            "ret_code": 0,
            "target_unit": { "unit_id": 100, "unit_level": 18 },
            "unit_storage_list": []
        });
        assert!(apply_live_update(&mut snapshot, &req, &resp_empty));
        assert_eq!(snapshot["unit_list"][0]["unit_level"], 18);
        assert_eq!(snapshot["unit_storage_list"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn awaken_unit_second_updates_master_id_and_metadata() {
        let mut snapshot = json!({
            "wizard_info": { "wizard_id": 1, "wizard_mana": 1000 },
            "tvalue": 100,
            "unit_list": [
                { "unit_id": 200, "unit_master_id": 16815, "class": 5, "unit_level": 35 }
            ],
            "runes": []
        });
        let req = json!({ "command": "AwakenUnitSecond", "unit_id": 200 });
        let resp = json!({
            "command": "AwakenUnitSecond",
            "ret_code": 0,
            "tvalue": 500,
            "wizard_info": { "wizard_id": 1, "wizard_mana": 900 },
            "unit_info": { "unit_id": 200, "unit_master_id": 16835, "unit_level": 35 }
        });

        assert!(apply_live_update(&mut snapshot, &req, &resp));
        assert_eq!(snapshot["unit_list"][0]["unit_master_id"], 16835);
        assert_eq!(snapshot["wizard_info"]["wizard_mana"], 900);
        assert_eq!(snapshot["tvalue"], 500);
    }
}
