use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// Status returned by [`ensure_streamlabs_ui_patched`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchStatus {
    /// Host plugin is not installed under a Streamlabs Desktop `resources/app.asar` tree.
    NotStreamlabs,
    /// `force-local-bundles` and all `native_alert_player` UI anchors are already present.
    AlreadyPatched,
    /// Restored `force-local-bundles` and/or patched `resources/app.asar`.
    Patched,
}

const DISPLAY_DATA_ENTRY: &str = concat!(
    "native_alert_player:{name:\"Better Alerts\",",
    "description:\"Hardware-accelerated Edge WebView2 GPU alert player.\",",
    "shortDesc:\"Better GPU Alerts\",",
    "demoFilename:\"media.png\",",
    "supportList:[\"TikFinity\",\"StreamElements\",\"Streamlabs\",\"HTML5 / WebM\"],",
    "icon:\"fas fa-globe\",group:\"media\"},"
);

struct UiAnchor {
    name: &'static str,
    prefix: &'static str,
    insertion: &'static str,
    open_delim: char,
    close_delim: char,
}

const UI_ANCHORS: &[UiAnchor] = &[
    UiAnchor {
        name: "availableAllowlistedTypes",
        prefix: "availableAllowlistedTypes=[",
        insertion: "{description:\"Better Alerts\",value:\"native_alert_player\"},",
        open_delim: '[',
        close_delim: ']',
    },
    UiAnchor {
        name: "SourceDisplayData",
        prefix: "SourceDisplayData=()=>({",
        insertion: DISPLAY_DATA_ENTRY,
        open_delim: '{',
        close_delim: '}',
    },
    UiAnchor {
        name: "essentialSourcesOrder",
        prefix: "essentialSourcesOrder=[",
        insertion: "\"native_alert_player\",",
        open_delim: '[',
        close_delim: ']',
    },
    UiAnchor {
        name: "essentialDefaults",
        prefix: "essentialDefaults:availableSources.filter((source=>[",
        insertion: "\"native_alert_player\",",
        open_delim: '[',
        close_delim: ']',
    },
    UiAnchor {
        name: "windowsSources",
        prefix: "windowsSources=[",
        insertion: "\"native_alert_player\",",
        open_delim: '[',
        close_delim: ']',
    },
];

const EDIT_MENU_PREFIX: &str = "appendEditMenuItems(){";
const DUPLICATE_MENU_LEGACY_START: &str = "if(this.source&&\"browser_source\"===this.source.type){this.append({label:\"Duplicate as Better Alert\"";
const DUPLICATE_MENU_LEGACY_V2: &str = "/*ba_dup_v2*/";
const DUPLICATE_MENU_LEGACY_V3: &str = "/*ba_dup_v3*/";
const DUPLICATE_MENU_MARKER: &str = "/*ba_dup_v4*/";
const DUPLICATE_MENU_INJECTION: &str = concat!(
    "/*ba_dup_v4*/",
    "if(this.source&&\"browser_source\"===this.source.type){",
    "this.append({label:\"Duplicate as Better Alert\",click:async()=>{try{",
    "const src=this.source,sc=this.scene||(this.scenesService&&this.scenesService.views&&this.scenesService.views.activeScene),ecs=this.editorCommandsService;",
    "if(!src||!sc||!ecs||!ecs.actions)return;",
    "const pmap={};",
    "try{const fdata=src.getPropertiesFormData?await src.getPropertiesFormData():[];if(Array.isArray(fdata)){for(const item of fdata){if(item&&item.name)pmap[item.name]=item.value;}}}catch(_){}",
    "try{const rawS=src.getSettings?await src.getSettings():null;if(rawS&&typeof rawS===\"object\"){for(const k of Object.keys(rawS)){if(void 0===pmap[k])pmap[k]=rawS[k];}}}catch(_){}",
    "let url=typeof pmap.url===\"string\"?pmap.url.trim():\"\";",
    "if(!url&&pmap.is_local_file&&typeof pmap.local_file===\"string\"&&pmap.local_file){",
    "url=\"file:///\"+pmap.local_file.replace(/\\\\/g,\"/\").replace(/^\\/+/,\"\");",
    "}",
    "const w=Math.max(128,Math.min(3840,Math.round(Number(pmap.width)||Number(src.width)||1920)));",
    "const h=Math.max(128,Math.min(2160,Math.round(Number(pmap.height)||Number(src.height)||1080)));",
    "const newName=\"Better Alerts - \"+(src.name||\"Browser\");",
    "const selSvc=this.selectionService&&this.selectionService.views&&this.selectionService.views.globalSelection;",
    "const lastSel=this.options&&this.options.showSceneItemMenu&&selSvc&&selSvc.getLastSelected?selSvc.getLastSelected():null;",
    "const orig=(lastSel&&lastSel.sourceId===src.sourceId)?lastSel:(sc.getItems?sc.getItems().find((it=>it.sourceId===src.sourceId)):null);",
    "const disp=(orig&&orig.display)||(this.options&&this.options.display)||\"horizontal\";",
    "const nativeSettings={alert_endpoint_url:url,canvas_width:w,canvas_height:h,mute_audio:Boolean(src.muted),shutdown_when_hidden:Boolean(pmap.shutdown)};",
    "const created=await ecs.actions.return.executeCommand(\"CreateNewItemCommand\",sc.id,newName,\"native_alert_player\",nativeSettings,{sourceAddOptions:{},display:disp});",
    "const newId=created&&(created.sceneItemId||created.id);",
    "if(!newId)return;",
    "for(let t=0;t<25&&!(sc.getItem&&sc.getItem(newId));t++){await new Promise((r=>setTimeout(r,20)));}",
    "const newSel=sc.getSelection?sc.getSelection([newId]):null;",
    "if(orig&&newSel){",
    "const tr=orig.transform||{};",
    "if(tr.rotation)try{await ecs.actions.return.executeCommand(\"RotateItemsCommand\",newSel,tr.rotation);}catch(_){}",
    "if(tr.scale&&(1!==tr.scale.x||1!==tr.scale.y))try{await ecs.actions.return.executeCommand(\"ResizeItemsCommand\",newSel,{x:tr.scale.x,y:tr.scale.y},{x:0,y:0},disp);}catch(_){}",
    "const crop=tr.crop||{top:0,right:0,bottom:0,left:0};",
    "const pos=tr.position||{x:0,y:0};",
    "try{await ecs.actions.return.executeCommand(\"CropItemsCommand\",newSel,{top:crop.top||0,right:crop.right||0,bottom:crop.bottom||0,left:crop.left||0},{x:pos.x||0,y:pos.y||0},disp);}catch(_){}",
    "if(orig.visible===!1)try{await ecs.actions.return.executeCommand(\"HideItemsCommand\",newSel,!0);}catch(_){}",
    "if(void 0!==orig.scaleFilter&&0!==orig.scaleFilter)try{await ecs.actions.return.executeCommand(\"SetScaleFilterCommand\",newSel,orig.scaleFilter);}catch(_){}",
    "if(void 0!==orig.blendingMode&&0!==orig.blendingMode)try{await ecs.actions.return.executeCommand(\"SetBlendingModeCommand\",newSel,orig.blendingMode);}catch(_){}",
    "if(void 0!==orig.blendingMethod&&0!==orig.blendingMethod)try{await ecs.actions.return.executeCommand(\"SetBlendingMethodCommand\",newSel,orig.blendingMethod);}catch(_){}",
    "if(orig.id)try{await ecs.actions.return.executeCommand(\"ReorderNodesCommand\",newSel,orig.id,\"before\");}catch(_){}",
    "}",
    "if(this.selectionService&&this.selectionService.actions&&this.selectionService.actions.select)try{this.selectionService.actions.select([newId]);}catch(_){}",
    "}catch(e){console.error(\"Better Alerts duplicate failed\",e)}",
    "}});}"
);

/// Walks upward from `dll_path` to find a Streamlabs Desktop root containing `resources/app.asar`.
pub fn find_streamlabs_root(dll_path: &Path) -> Option<PathBuf> {
    for ancestor in dll_path.ancestors() {
        if ancestor.join("resources").join("app.asar").is_file() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// Ensures Streamlabs Desktop's `force-local-bundles` marker and `resources/app.asar` UI hooks
/// include `native_alert_player` (e.g. after a Streamlabs auto-update overwrote `app.asar`).
pub fn ensure_streamlabs_ui_patched(dll_path: &Path) -> Result<PatchStatus, String> {
    let Some(slobs_root) = find_streamlabs_root(dll_path) else {
        return Ok(PatchStatus::NotStreamlabs);
    };

    let mut changed = false;
    let force_flag = slobs_root.join("force-local-bundles");
    if !force_flag.exists() {
        fs::write(&force_flag, b"")
            .map_err(|e| format!("Failed creating {}: {e}", force_flag.display()))?;
        changed = true;
    }

    let asar_path = slobs_root.join("resources").join("app.asar");
    if patch_asar_file(&asar_path, &asar_path)? {
        changed = true;
    }

    if changed {
        Ok(PatchStatus::Patched)
    } else {
        Ok(PatchStatus::AlreadyPatched)
    }
}

/// Restores `resources/app.asar` from `resources/app.asar.bak` if a backup exists and removes
/// the sibling `force-local-bundles` marker file.
pub fn restore_streamlabs_ui(asar_path: &Path) -> Result<bool, String> {
    let mut restored = false;
    let bak_path = PathBuf::from(format!("{}.bak", asar_path.display()));
    if bak_path.is_file() {
        fs::copy(&bak_path, asar_path)
            .map_err(|e| format!("Failed restoring {}: {e}", asar_path.display()))?;
        restored = true;
    }

    if let Some(slobs_root) = asar_path.parent().and_then(Path::parent) {
        let force_flag = slobs_root.join("force-local-bundles");
        if force_flag.is_file() {
            fs::remove_file(&force_flag)
                .map_err(|e| format!("Failed removing {}: {e}", force_flag.display()))?;
            restored = true;
        }
    }

    Ok(restored)
}

/// Patches `bundles/renderer.*.js` inside `src_asar` if needed and writes the updated ASAR to `dest_asar`.
/// Returns `Ok(true)` if any bundle was modified, or `Ok(false)` if already patched.
pub fn patch_asar_file(src_asar: &Path, dest_asar: &Path) -> Result<bool, String> {
    let raw = fs::read(src_asar)
        .map_err(|e| format!("Failed reading {}: {e}", src_asar.display()))?;
    let parsed = parse_asar_archive(&raw)?;

    let renderer_paths = collect_renderer_bundle_paths(&parsed.header);
    if renderer_paths.is_empty() {
        return Err(format!(
            "No bundles/renderer.*.js entry found inside {}",
            src_asar.display()
        ));
    }

    let mut replacements: HashMap<String, Vec<u8>> = HashMap::new();
    for rel_path in &renderer_paths {
        let entry = lookup_file_entry(&parsed.header, rel_path)
            .ok_or_else(|| format!("Missing header entry for {rel_path}"))?;
        let offset = parse_entry_offset(entry, rel_path)?;
        let size = parse_entry_size(entry, rel_path)?;
        let start = parsed
            .data_base
            .checked_add(offset)
            .ok_or_else(|| format!("Offset overflow for {rel_path}"))?;
        let end = start
            .checked_add(size)
            .ok_or_else(|| format!("Size overflow for {rel_path}"))?;
        if end > raw.len() {
            return Err(format!(
                "ASAR entry {rel_path} out of bounds ({end} > {})",
                raw.len()
            ));
        }

        let js_text = std::str::from_utf8(&raw[start..end])
            .map_err(|e| format!("{rel_path} is not valid UTF-8: {e}"))?;
        if let Some(patched) = patch_renderer_bundle_js(js_text)? {
            replacements.insert(rel_path.clone(), patched.into_bytes());
        }
    }

    if replacements.is_empty() {
        if src_asar != dest_asar {
            fs::copy(src_asar, dest_asar)
                .map_err(|e| format!("Failed copying {} to {}: {e}", src_asar.display(), dest_asar.display()))?;
        }
        return Ok(false);
    }

    if src_asar == dest_asar {
        let bak_path = PathBuf::from(format!("{}.bak", src_asar.display()));
        if !bak_path.exists() {
            fs::copy(src_asar, &bak_path)
                .map_err(|e| format!("Failed creating backup {}: {e}", bak_path.display()))?;
        }
    }

    write_rebuilt_asar(&raw, parsed.data_base, parsed.header, &replacements, dest_asar)?;
    Ok(true)
}

/// Applies the 5 version-resilient UI injections to a Streamlabs `renderer.*.js` bundle.
/// Returns `Ok(None)` when all 5 anchors already include `native_alert_player`.
pub fn patch_renderer_bundle_js(js: &str) -> Result<Option<String>, String> {
    let mut work = js.to_owned();
    let mut any_changed = false;

    for anchor in UI_ANCHORS {
        let mut matches = work.match_indices(anchor.prefix);
        let Some((pos, _)) = matches.next() else {
            return Err(format!(
                "Missing Streamlabs UI anchor `{}` in renderer bundle",
                anchor.name
            ));
        };
        if matches.next().is_some() {
            return Err(format!(
                "Ambiguous Streamlabs UI anchor `{}` matched multiple times",
                anchor.name
            ));
        }

        let body_start = pos + anchor.prefix.len();
        let body_end = find_closing_delim(&work, body_start, anchor.open_delim, anchor.close_delim)
            .unwrap_or_else(|| work.len().min(body_start + 8192));
        if work[body_start..body_end].contains("native_alert_player") {
            let upgraded = match anchor.name {
                "availableAllowlistedTypes" => {
                    let old_desc = "{description:\"Native Alert Player\",value:\"native_alert_player\"}";
                    let new_desc = "{description:\"Better Alerts\",value:\"native_alert_player\"}";
                    if work[body_start..body_end].contains(old_desc) {
                        let replaced = work[body_start..body_end].replace(old_desc, new_desc);
                        work.replace_range(body_start..body_end, &replaced);
                        true
                    } else {
                        false
                    }
                }
                "SourceDisplayData" => {
                    let slice = &work[body_start..body_end];
                    if let Some(entry_rel) = slice.find("native_alert_player:{") {
                        let entry_abs = body_start + entry_rel;
                        let entry_end = find_closing_delim(
                            &work,
                            entry_abs + "native_alert_player:{".len(),
                            '{',
                            '}',
                        )
                        .unwrap_or(body_end);
                        let orig_entry = &work[entry_abs..entry_end];
                        let updated_entry = orig_entry
                            .replace("name:\"Native Alert Player\"", "name:\"Better Alerts\"")
                            .replace("shortDesc:\"Native GPU Web Alerts\"", "shortDesc:\"Better GPU Alerts\"")
                            .replace("icon:\"far fa-file-video\"", "icon:\"fas fa-globe\"");
                        if updated_entry != orig_entry {
                            work.replace_range(entry_abs..entry_end, &updated_entry);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
                _ => false,
            };
            if upgraded {
                any_changed = true;
            }
            continue;
        }

        work.insert_str(body_start, anchor.insertion);
        any_changed = true;
    }

    let mut edit_matches = work.match_indices(EDIT_MENU_PREFIX);
    if let (Some((pos, _)), None) = (edit_matches.next(), edit_matches.next()) {
        let body_start = pos + EDIT_MENU_PREFIX.len();
        let body_end = find_closing_delim(&work, body_start, '{', '}')
            .unwrap_or_else(|| work.len().min(body_start + 16384));
        if !work[body_start..body_end].contains(DUPLICATE_MENU_MARKER) {
            let body_slice = &work[body_start..body_end];
            if body_slice.starts_with(DUPLICATE_MENU_LEGACY_V3)
                || body_slice.starts_with(DUPLICATE_MENU_LEGACY_V2)
                || body_slice.starts_with(DUPLICATE_MENU_LEGACY_START)
            {
                if let Some(open_rel) = body_slice.find('{') {
                    if let Some(close_abs) =
                        find_closing_delim(&work, body_start + open_rel + 1, '{', '}')
                    {
                        work.replace_range(body_start..=close_abs, DUPLICATE_MENU_INJECTION);
                        any_changed = true;
                    }
                }
            } else {
                work.insert_str(body_start, DUPLICATE_MENU_INJECTION);
                any_changed = true;
            }
        }
    }

    if any_changed {
        Ok(Some(work))
    } else {
        Ok(None)
    }
}

fn find_closing_delim(text: &str, start: usize, open_ch: char, close_ch: char) -> Option<usize> {
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (rel_idx, ch) in text[start..].char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }

        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            c if c == open_ch => depth += 1,
            c if c == close_ch => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + rel_idx);
                }
            }
            _ => {}
        }
    }
    None
}

struct ParsedAsar {
    data_base: usize,
    header: Value,
}

fn parse_asar_archive(raw: &[u8]) -> Result<ParsedAsar, String> {
    if raw.len() < 16 {
        return Err("ASAR archive too small for header".into());
    }
    let magic = u32::from_le_bytes(raw[0..4].try_into().unwrap());
    let header_pickle_size = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
    let _header_string_size = u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize;
    let json_len = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;

    if magic != 4 {
        return Err(format!("Unexpected ASAR pickle magic {magic}"));
    }
    let data_base = 8usize
        .checked_add(header_pickle_size)
        .ok_or_else(|| "ASAR header_pickle_size overflow".to_string())?;
    let json_end = 16usize
        .checked_add(json_len)
        .ok_or_else(|| "ASAR json_len overflow".to_string())?;
    if json_end > raw.len() || data_base > raw.len() || data_base < json_end {
        return Err("Corrupt ASAR header bounds".into());
    }

    let header: Value = serde_json::from_slice(&raw[16..json_end])
        .map_err(|e| format!("Failed parsing ASAR header JSON: {e}"))?;
    Ok(ParsedAsar { data_base, header })
}

fn collect_renderer_bundle_paths(header: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(bundles) = header
        .get("files")
        .and_then(|f| f.get("bundles"))
        .and_then(|b| b.get("files"))
        .and_then(Value::as_object)
    else {
        return out;
    };

    for (name, entry) in bundles {
        if name.starts_with("renderer.")
            && name.ends_with(".js")
            && entry.get("files").is_none()
            && !entry.get("unpacked").and_then(Value::as_bool).unwrap_or(false)
        {
            out.push(format!("bundles/{name}"));
        }
    }
    out.sort();
    out
}

fn lookup_file_entry<'a>(header: &'a Value, rel_path: &str) -> Option<&'a Value> {
    let mut cur = header;
    for part in rel_path.split('/') {
        cur = cur.get("files")?.get(part)?;
    }
    Some(cur)
}

fn parse_entry_offset(entry: &Value, rel_path: &str) -> Result<usize, String> {
    let offset_val = entry
        .get("offset")
        .ok_or_else(|| format!("Missing offset for {rel_path}"))?;
    if let Some(s) = offset_val.as_str() {
        s.parse::<usize>()
            .map_err(|e| format!("Invalid offset '{s}' for {rel_path}: {e}"))
    } else if let Some(n) = offset_val.as_u64() {
        Ok(n as usize)
    } else {
        Err(format!("Unsupported offset type for {rel_path}"))
    }
}

fn parse_entry_size(entry: &Value, rel_path: &str) -> Result<usize, String> {
    entry
        .get("size")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| format!("Missing size for {rel_path}"))
}

#[derive(Clone)]
struct PackedSpan {
    rel_path: String,
    old_offset: usize,
    old_size: usize,
}

fn collect_packed_spans(node: &Value, prefix: &str, out: &mut Vec<PackedSpan>) -> Result<(), String> {
    let Some(files) = node.get("files").and_then(Value::as_object) else {
        return Ok(());
    };

    for (name, child) in files {
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if child.get("files").is_some() {
            collect_packed_spans(child, &rel, out)?;
            continue;
        }
        if child.get("unpacked").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if child.get("offset").is_none() {
            continue;
        }
        out.push(PackedSpan {
            old_offset: parse_entry_offset(child, &rel)?,
            old_size: parse_entry_size(child, &rel)?,
            rel_path: rel,
        });
    }
    Ok(())
}

fn update_entry_metadata(
    header: &mut Value,
    rel_path: &str,
    new_offset: usize,
    replaced_payload: Option<&[u8]>,
) -> Result<(), String> {
    let mut cur = header;
    for part in rel_path.split('/') {
        cur = cur
            .get_mut("files")
            .and_then(|f| f.get_mut(part))
            .ok_or_else(|| format!("Missing mutable header node for {rel_path}"))?;
    }

    let obj = cur
        .as_object_mut()
        .ok_or_else(|| format!("Header entry for {rel_path} is not an object"))?;
    obj.insert("offset".into(), Value::String(new_offset.to_string()));

    if let Some(bytes) = replaced_payload {
        obj.insert("size".into(), Value::Number((bytes.len() as u64).into()));
        if let Some(integrity) = obj.get_mut("integrity").and_then(Value::as_object_mut) {
            let block_size = integrity
                .get("blockSize")
                .and_then(Value::as_u64)
                .unwrap_or(4 * 1024 * 1024) as usize;
            let total_hash = hex::encode(Sha256::digest(bytes));
            let mut block_hashes = Vec::new();
            if bytes.is_empty() {
                block_hashes.push(Value::String(total_hash.clone()));
            } else {
                for chunk in bytes.chunks(block_size.max(1)) {
                    block_hashes.push(Value::String(hex::encode(Sha256::digest(chunk))));
                }
            }
            integrity.insert("algorithm".into(), Value::String("SHA256".into()));
            integrity.insert("hash".into(), Value::String(total_hash));
            integrity.insert("blocks".into(), Value::Array(block_hashes));
        }
    }

    Ok(())
}

fn write_rebuilt_asar(
    raw: &[u8],
    data_base: usize,
    mut header: Value,
    replacements: &HashMap<String, Vec<u8>>,
    dest_asar: &Path,
) -> Result<(), String> {
    let mut spans = Vec::new();
    collect_packed_spans(&header, "", &mut spans)?;
    spans.sort_by_key(|s| (s.old_offset, s.old_size));

    let mut cursor = 0usize;
    let mut write_order: Vec<(String, usize, usize, bool)> = Vec::with_capacity(spans.len());
    for span in &spans {
        let replacement = replacements.get(&span.rel_path);
        let new_size = replacement.map(|b| b.len()).unwrap_or(span.old_size);
        update_entry_metadata(
            &mut header,
            &span.rel_path,
            cursor,
            replacement.map(Vec::as_slice),
        )?;
        write_order.push((
            span.rel_path.clone(),
            span.old_offset,
            span.old_size,
            replacement.is_some(),
        ));
        cursor = cursor
            .checked_add(new_size)
            .ok_or_else(|| "Rebuilt ASAR payload size overflow".to_string())?;
    }

    let json_bytes =
        serde_json::to_vec(&header).map_err(|e| format!("Failed serializing ASAR header: {e}"))?;
    let json_len = json_bytes.len();
    let aligned_json_len = (json_len + 3) & !3;
    let padding = aligned_json_len - json_len;

    let header_pickle_size = u32::try_from(aligned_json_len + 8)
        .map_err(|_| "ASAR header too large".to_string())?;
    let header_string_size = u32::try_from(aligned_json_len + 4)
        .map_err(|_| "ASAR header string too large".to_string())?;
    let json_len_u32 = u32::try_from(json_len).map_err(|_| "ASAR JSON too large".to_string())?;

    let tmp_path = PathBuf::from(format!("{}.tmp", dest_asar.display()));
    {
        let file = File::create(&tmp_path)
            .map_err(|e| format!("Failed creating {}: {e}", tmp_path.display()))?;
        let mut writer = BufWriter::new(file);
        writer
            .write_all(&4u32.to_le_bytes())
            .and_then(|_| writer.write_all(&header_pickle_size.to_le_bytes()))
            .and_then(|_| writer.write_all(&header_string_size.to_le_bytes()))
            .and_then(|_| writer.write_all(&json_len_u32.to_le_bytes()))
            .and_then(|_| writer.write_all(&json_bytes))
            .and_then(|_| writer.write_all(&[0u8; 4][..padding]))
            .map_err(|e| format!("Failed writing ASAR header to {}: {e}", tmp_path.display()))?;

        for (rel_path, old_offset, old_size, is_replaced) in &write_order {
            if *is_replaced {
                let bytes = &replacements[rel_path];
                writer.write_all(bytes)
                    .map_err(|e| format!("Failed writing {rel_path}: {e}"))?;
            } else {
                let start = data_base + old_offset;
                let end = start + old_size;
                if end > raw.len() {
                    return Err(format!("Source payload for {rel_path} out of bounds"));
                }
                writer.write_all(&raw[start..end])
                    .map_err(|e| format!("Failed copying {rel_path}: {e}"))?;
            }
        }
        writer
            .flush()
            .map_err(|e| format!("Failed flushing {}: {e}", tmp_path.display()))?;
    }

    fs::rename(&tmp_path, dest_asar).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!(
            "Failed replacing {} (is Streamlabs still locking it?): {e}",
            dest_asar.display()
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn sample_renderer_js(extra: &str) -> String {
        format!(
            concat!(
                "var availableAllowlistedTypes=[{{description:\"Browser\",value:\"browser_source\"}}];",
                "var SourceDisplayData=()=>({{browser_source:{{name:\"Browser\"}}}});",
                "var essentialSourcesOrder=[\"game_capture\",\"browser_source\"];",
                "var o={{essentialDefaults:availableSources.filter((source=>[\"game_capture\"{extra}]))}};",
                "var windowsSources=[\"game_capture\",\"ffmpeg_source\"];"
            ),
            extra = extra
        )
    }

    fn build_test_asar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut bundles = serde_json::Map::new();
        let mut data = Vec::new();
        for (name, bytes) in entries {
            let offset = data.len();
            data.extend_from_slice(bytes);
            let hash = hex::encode(Sha256::digest(bytes));
            bundles.insert(
                (*name).to_string(),
                serde_json::json!({
                    "offset": offset.to_string(),
                    "size": bytes.len(),
                    "integrity": {
                        "algorithm": "SHA256",
                        "hash": hash,
                        "blockSize": 4194304,
                        "blocks": [hash]
                    }
                }),
            );
        }

        let header = serde_json::json!({
            "files": {
                "bundles": {
                    "files": bundles
                }
            }
        });
        let json_bytes = serde_json::to_vec(&header).unwrap();
        let aligned = (json_bytes.len() + 3) & !3;
        let pad = aligned - json_bytes.len();
        let mut out = Vec::new();
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&((aligned + 8) as u32).to_le_bytes());
        out.extend_from_slice(&((aligned + 4) as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&json_bytes);
        out.extend_from_slice(&[0u8; 4][..pad]);
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn patches_and_is_idempotent_and_version_resilient() {
        let newer_slobs_js = sample_renderer_js(",\"future_source_v2\"");
        let patched = patch_renderer_bundle_js(&newer_slobs_js)
            .expect("patch succeeds")
            .expect("changes applied");

        assert!(patched.contains(DISPLAY_DATA_ENTRY));
        assert!(patched.contains("\"Better Alerts\""));
        assert!(patched.contains("\"fas fa-globe\""));
        assert!(patched.contains("\"native_alert_player\""));
        assert_eq!(patched.matches("native_alert_player:{").count(), 1);

        // Upgrades legacy "Native Alert Player" labels & old file-video icon to "Better Alerts" + globe.
        let legacy = patched
            .replace("\"Better Alerts\"", "\"Native Alert Player\"")
            .replace("icon:\"fas fa-globe\"", "icon:\"far fa-file-video\"");
        let upgraded = patch_renderer_bundle_js(&legacy)
            .expect("upgrade succeeds")
            .expect("legacy label upgraded");
        assert!(upgraded.contains("\"Better Alerts\""));
        assert!(upgraded.contains("icon:\"fas fa-globe\""));
        assert!(!upgraded.contains("Native Alert Player"));

        // Idempotent on second pass.
        let second = patch_renderer_bundle_js(&patched).expect("second pass ok");
        assert!(second.is_none());
    }

    #[test]
    fn patches_edit_menu_duplicate_option_idempotently() {
        let with_menu = format!(
            "{}class EditMenu{{appendEditMenuItems(){{this.append({{label:\"Copy\"}});}}}}",
            sample_renderer_js("")
        );
        let patched = patch_renderer_bundle_js(&with_menu)
            .expect("patch succeeds")
            .expect("changes applied");
        assert!(patched.contains(DUPLICATE_MENU_MARKER));
        assert!(patched.contains("CreateNewItemCommand"));
        assert!(patched.contains("getPropertiesFormData"));
        assert!(patched.contains("Better Alerts - "));
        assert_eq!(patched.matches(DUPLICATE_MENU_MARKER).count(), 1);

        let second = patch_renderer_bundle_js(&patched).expect("second pass ok");
        assert!(second.is_none());

        // Upgrades legacy v1 and v2 injections cleanly to v3.
        for legacy in [
            format!(
                "{}class EditMenu{{appendEditMenuItems(){{{}this.append({{label:\"Copy\"}});}}}}",
                sample_renderer_js(""),
                concat!(
                    "if(this.source&&\"browser_source\"===this.source.type){",
                    "this.append({label:\"Duplicate as Better Alert\",click:()=>{const x=1;}});" ,
                    "}"
                )
            ),
            format!(
                "{}class EditMenu{{appendEditMenuItems(){{{}this.append({{label:\"Copy\"}});}}}}",
                sample_renderer_js(""),
                concat!(
                    "/*ba_dup_v2*/if(this.source&&\"browser_source\"===this.source.type){",
                    "this.append({label:\"Duplicate as Better Alert\",click:()=>{const x=2;}});" ,
                    "}"
                )
            ),
        ] {
            let upgraded = patch_renderer_bundle_js(&legacy)
                .expect("upgrade succeeds")
                .expect("legacy replaced with v3");
            assert!(upgraded.contains(DUPLICATE_MENU_MARKER));
            assert!(upgraded.contains("getPropertiesFormData"));
            assert_eq!(upgraded.matches("Duplicate as Better Alert").count(), 1);
        }
    }

    #[test]
    fn round_trips_asar_and_restores_cleanly() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("slobs_patcher_test_{nanos}"));
        let resources = root.join("resources");
        let plugin_dir = root
            .join("resources")
            .join("app.asar.unpacked")
            .join("node_modules")
            .join("obs-studio-node")
            .join("obs-plugins")
            .join("64bit");
        fs::create_dir_all(&plugin_dir).unwrap();
        let dll_path = plugin_dir.join("alert-engine-host.dll");
        fs::write(&dll_path, b"dll").unwrap();

        let js = sample_renderer_js("");
        let other = b"console.log('keep-me');";
        let asar_bytes = build_test_asar(&[
            ("renderer.abc123.js", js.as_bytes()),
            ("vendor.xyz.js", other),
        ]);
        let asar_path = resources.join("app.asar");
        fs::write(&asar_path, &asar_bytes).unwrap();

        assert_eq!(
            ensure_streamlabs_ui_patched(&dll_path).unwrap(),
            PatchStatus::Patched
        );
        assert!(root.join("force-local-bundles").is_file());
        assert!(resources.join("app.asar.bak").is_file());

        // Second check sees everything already in place.
        assert_eq!(
            ensure_streamlabs_ui_patched(&dll_path).unwrap(),
            PatchStatus::AlreadyPatched
        );

        // Parse rebuilt ASAR and verify both files & updated integrity hash.
        let rebuilt = fs::read(&asar_path).unwrap();
        let parsed = parse_asar_archive(&rebuilt).unwrap();
        let renderer_entry = lookup_file_entry(&parsed.header, "bundles/renderer.abc123.js").unwrap();
        let r_off = parse_entry_offset(renderer_entry, "bundles/renderer.abc123.js").unwrap();
        let r_size = parse_entry_size(renderer_entry, "bundles/renderer.abc123.js").unwrap();
        let r_text = std::str::from_utf8(
            &rebuilt[parsed.data_base + r_off..parsed.data_base + r_off + r_size],
        )
        .unwrap();
        assert!(r_text.contains("Better Alerts"));
        let expected_hash = hex::encode(Sha256::digest(r_text.as_bytes()));
        assert_eq!(
            renderer_entry["integrity"]["hash"].as_str().unwrap(),
            expected_hash
        );

        let vendor_entry = lookup_file_entry(&parsed.header, "bundles/vendor.xyz.js").unwrap();
        let v_off = parse_entry_offset(vendor_entry, "bundles/vendor.xyz.js").unwrap();
        let v_size = parse_entry_size(vendor_entry, "bundles/vendor.xyz.js").unwrap();
        assert_eq!(
            &rebuilt[parsed.data_base + v_off..parsed.data_base + v_off + v_size],
            other
        );

        // Restore undoes ASAR and removes force-local-bundles.
        assert!(restore_streamlabs_ui(&asar_path).unwrap());
        assert!(!root.join("force-local-bundles").exists());
        assert_eq!(fs::read(&asar_path).unwrap(), asar_bytes);

        let _ = fs::remove_dir_all(&root);
    }
}
