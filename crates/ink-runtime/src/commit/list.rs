//! Bulk native lists arrive in bounded pages. Decode every page before publishing
//! one commit, so a rejected page cannot leave a partially updated native tree.
use super::{Id, check_size, json};
use ink_protocol::{HostKind, Operation};
use rquickjs::{Array, Ctx, Exception, Object, Result, TypedArray};
use serde_json::{Map, Value};

const MAX_ROWS: usize = 100_000;
const MAX_PAGE: usize = 256;
const MAX_LIST_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn read_pages<'js>(
    ctx: &Ctx<'js>,
    item: &Object<'js>,
    bytes: &mut usize,
    extra: &mut usize,
) -> Result<Operation> {
    let id = item.get::<_, Id>("id")?.0;
    let create = item.get::<_, bool>("create")?;
    let mut props: Map<String, Value> = json(ctx, item, "props", bytes)?;
    let measurement: Value = json(ctx, item, "measurement", bytes)?;
    let measurement_bytes = match &measurement {
        Value::Null | Value::Number(_) => 8,
        Value::String(s) => s.len(),
        _ => return Err(Exception::throw_type(ctx, "Invalid list measurement key")),
    };
    let pages: Array = item.get("pages")?;
    if pages.len() > MAX_ROWS.div_ceil(MAX_PAGE) {
        return Err(Exception::throw_range(ctx, "Too many list pages"));
    }
    let mut records = Vec::new();
    for page in pages.iter::<Object>() {
        let page = page?;
        let keys: Array = page.get("keys")?;
        let mut size = 0;
        let values: Vec<Value> = json(ctx, &page, "values", &mut size)?;
        if keys.is_empty() || keys.len() > MAX_PAGE || records.len() + keys.len() > MAX_ROWS {
            return Err(Exception::throw_range(ctx, "Invalid list page size"));
        }
        if values.len() != keys.len() {
            return Err(Exception::throw_type(
                ctx,
                "List page keys and values differ",
            ));
        }
        for (key, values) in keys.iter::<String>().zip(values) {
            let key = key?;
            size += key.len() + measurement_bytes + 32;
            check_size(ctx, size)?;
            let mut record = Map::new();
            record.insert("key".into(), Value::String(key));
            record.insert("values".into(), values);
            record.insert("measurementKey".into(), measurement.clone());
            records.push(Value::Object(record));
        }
        *extra += size;
        if *extra > MAX_LIST_BYTES {
            return Err(Exception::throw_range(ctx, "List batch is too large"));
        }
    }
    if let Some(indices) = item.get::<_, Option<TypedArray<u32>>>("indices")? {
        let raw = indices
            .as_raw()
            .ok_or_else(|| Exception::throw_type(ctx, "Detached list indices"))?;
        if create || props.contains_key("itemSplice") || raw.len() != records.len() * 4 {
            return Err(Exception::throw_type(ctx, "Invalid list indices"));
        }
        *extra += raw.len();
        if *extra > MAX_LIST_BYTES {
            return Err(Exception::throw_range(ctx, "List batch is too large"));
        }
        // Copy while the view cannot be detached by JS.
        let data = unsafe { raw.as_ref() };
        let positions = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| Value::from(u32::from_ne_bytes(*word)))
            .collect();
        props.insert("itemIndices".into(), Value::Array(positions));
    }
    if !create && let Some(Value::Object(splice)) = props.get_mut("itemSplice") {
        splice.insert("items".into(), Value::Array(records));
    } else {
        props.insert(
            if create { "items" } else { "itemChanges" }.into(),
            Value::Array(records),
        );
    }
    Ok(if create {
        Operation::Create {
            id,
            r#type: HostKind::NativeList,
            props,
        }
    } else {
        Operation::Update { id, props }
    })
}
