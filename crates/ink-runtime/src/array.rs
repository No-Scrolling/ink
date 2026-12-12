use rquickjs::{Ctx, Error, Function, Result, Value, atom::PredefinedAtom, qjs};

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
    ctx.globals()
        .prop("__inkFlatRecord", Function::new(ctx.clone(), flat_record)?)?;
    let ordinary = unsafe { qjs::JS_GetClassID(rquickjs::Object::new(ctx.clone())?.as_raw()) };
    ctx.globals().prop(
        "__inkSameRecord",
        Function::new(ctx.clone(), move |before, after| {
            same_record(before, after, ordinary)
        })?,
    )?;
    ctx.globals().set(
        "__inkIsDenseArray",
        Function::new(ctx.clone(), is_dense_array)?,
    )?;
    ctx.globals().set(
        "__inkArrayChanges",
        Function::new(ctx.clone(), array_changes)?,
    )?;
    ctx.globals().set(
        "__inkSameArrayRange",
        Function::new(ctx.clone(), same_array_range)?,
    )
}

fn is_dense_array(value: Value<'_>) -> Result<bool> {
    let ctx = value.ctx().as_raw().as_ptr();
    let array = value.as_raw();
    unsafe {
        // Reject proxies before inspecting properties.
        if qjs::JS_IsProxy(array) || !qjs::JS_IsArray(array) {
            return Ok(false);
        }

        // A real array's own length is always numeric data. Read its full u32
        // range without Array::len's signed-integer assumption.
        let length = qjs::JS_GetProperty(ctx, array, PredefinedAtom::Length as _);
        if qjs::JS_IsException(length) {
            return Err(Error::Exception);
        }
        let mut count = 0;
        let converted = qjs::JS_ToIndex(ctx, &mut count, length);
        qjs::JS_FreeValue(ctx, length);
        if converted < 0 {
            return Err(Error::Exception);
        }

        for index in 0..count as u32 {
            let Some(item) = own_item(ctx, array, index)? else {
                return Ok(false);
            };
            qjs::JS_FreeValue(ctx, item);
        }
        Ok(true)
    }
}

fn same_array_range(
    before: Value<'_>,
    earlier: u32,
    after: Value<'_>,
    later: u32,
    count: u32,
) -> Result<bool> {
    compare_range(before, earlier, after, later, count, |_| false)
}

// Collect just the changed offsets while validating the incoming array.
// Dense refreshes use the ordinary cooperative projector.
fn array_changes(before: Value<'_>, after: Value<'_>, count: u32) -> Result<Option<Vec<u32>>> {
    let mut indices = Vec::new();
    let complete = compare_range(before, 0, after, 0, count, |index| {
        if indices.len() == 32 {
            return false;
        }
        indices.push(index);
        true
    })?;
    Ok(complete.then_some(indices))
}

fn compare_range(
    before: Value<'_>,
    earlier: u32,
    after: Value<'_>,
    later: u32,
    count: u32,
    mut changed: impl FnMut(u32) -> bool,
) -> Result<bool> {
    let ctx = before.ctx().as_raw().as_ptr();
    let before = before.as_raw();
    let after = after.as_raw();
    let (Some(before_end), Some(after_end)) =
        (earlier.checked_add(count), later.checked_add(count))
    else {
        return Ok(false);
    };
    unsafe {
        if qjs::JS_IsProxy(before)
            || qjs::JS_IsProxy(after)
            || !qjs::JS_IsArray(before)
            || !qjs::JS_IsArray(after)
        {
            return Ok(false);
        }
        for (a, b) in (earlier..before_end).zip(later..after_end) {
            let Some(first) = own_item(ctx, before, a)? else {
                return Ok(false);
            };
            let Some(same) = same_value(ctx, first, own_item(ctx, after, b))? else {
                return Ok(false);
            };
            if !same && !changed(b) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

// Takes ownership of both values, even if reading the second one failed.
// A missing data descriptor must fall back rather than count as an edit.
unsafe fn same_value(
    ctx: *mut qjs::JSContext,
    first: qjs::JSValue,
    second: Result<Option<qjs::JSValue>>,
) -> Result<Option<bool>> {
    unsafe {
        let same = second.map(|value| {
            value.map(|value| {
                let equal = qjs::JS_IsSameValue(ctx, first, value);
                qjs::JS_FreeValue(ctx, value);
                equal
            })
        });
        qjs::JS_FreeValue(ctx, first);
        same
    }
}

// The caller must pass a real, non-proxy array from this context.
// A returned value is owned by the caller.
pub(super) unsafe fn own_item(
    ctx: *mut qjs::JSContext,
    array: qjs::JSValue,
    index: u32,
) -> Result<Option<qjs::JSValue>> {
    unsafe {
        let atom = qjs::JS_NewAtomUInt32(ctx, index);
        if atom == qjs::JS_ATOM_NULL {
            return Err(Error::Exception);
        }
        let result = own_data(ctx, array, atom);
        qjs::JS_FreeAtom(ctx, atom);
        result
    }
}

// The caller holds the atom and the non-proxy object until this returns.
unsafe fn own_data(
    ctx: *mut qjs::JSContext,
    object: qjs::JSValue,
    atom: qjs::JSAtom,
) -> Result<Option<qjs::JSValue>> {
    unsafe {
        let mut descriptor = qjs::JSPropertyDescriptor {
            flags: 0,
            value: qjs::JS_UNDEFINED,
            getter: qjs::JS_UNDEFINED,
            setter: qjs::JS_UNDEFINED,
        };
        let found = qjs::JS_GetOwnProperty(ctx, &mut descriptor, object, atom);
        // Data descriptors have no getter or setter to release.
        if found > 0 && descriptor.flags & qjs::JS_PROP_GETSET as i32 == 0 {
            return Ok(Some(descriptor.value));
        }
        qjs::JS_FreeValue(ctx, descriptor.getter);
        qjs::JS_FreeValue(ctx, descriptor.setter);
        qjs::JS_FreeValue(ctx, descriptor.value);
        if found < 0 {
            Err(Error::Exception)
        } else {
            Ok(None)
        }
    }
}

// The SDK checks the prototype. Only accept own primitive data, including
// non-enumerable and symbol slots. Nested records take the recursive JS path.
fn flat_record(value: Value<'_>) -> Result<bool> {
    let ctx = value.ctx().as_raw().as_ptr();
    let object = value.as_raw();
    unsafe {
        if !value.is_object() || qjs::JS_IsProxy(object) || qjs::JS_IsFunction(ctx, object) {
            return Ok(false);
        }
        with_keys(ctx, object, |keys| {
            for key in keys {
                let atom = key.atom;
                let Some(field) = own_data(ctx, object, atom)? else {
                    return Ok(false);
                };
                let primitive = !qjs::JS_IsObject(field);
                qjs::JS_FreeValue(ctx, field);
                if !primitive {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }
}

// Only field reads can be reused. A new wrapper may be equivalent even when it
// points at a large nested item, but nested replacements must be checked by JS.
fn same_record<'js>(
    before: Value<'js>,
    after: Value<'js>,
    ordinary: qjs::JSClassID,
) -> Result<bool> {
    let (Some(a), Some(b)) = (before.as_object(), after.as_object()) else {
        return Ok(false);
    };
    let ctx = before.ctx().as_raw().as_ptr();
    let left = before.as_raw();
    let right = after.as_raw();
    unsafe {
        if qjs::JS_GetClassID(left) != ordinary
            || qjs::JS_GetClassID(right) != ordinary
            || a.get_prototype() != b.get_prototype()
        {
            return Ok(false);
        }
        with_keys(ctx, left, |old| {
            with_keys(ctx, right, |new| {
                if old.len() != new.len() {
                    return Ok(false);
                }
                for (a, b) in old.iter().zip(new) {
                    if a.atom != b.atom || a.is_enumerable != b.is_enumerable {
                        return Ok(false);
                    }
                    let Some(first) = own_data(ctx, left, a.atom)? else {
                        return Ok(false);
                    };
                    if same_value(ctx, first, own_data(ctx, right, b.atom))? != Some(true) {
                        return Ok(false);
                    }
                }
                Ok(true)
            })
        })
    }
}

// The caller holds a non-proxy object from this context throughout inspection.
unsafe fn with_keys(
    ctx: *mut qjs::JSContext,
    object: qjs::JSValue,
    inspect: impl FnOnce(&[qjs::JSPropertyEnum]) -> Result<bool>,
) -> Result<bool> {
    unsafe {
        let mut names = std::ptr::null_mut();
        let mut count = 0;
        let flags =
            (qjs::JS_GPN_STRING_MASK | qjs::JS_GPN_SYMBOL_MASK | qjs::JS_GPN_SET_ENUM) as i32;
        if qjs::JS_GetOwnPropertyNames(ctx, &mut names, &mut count, object, flags) < 0 {
            return Err(Error::Exception);
        }
        let keys = if count == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(names, count as usize)
        };
        let result = inspect(keys);
        qjs::JS_FreePropertyEnum(ctx, names, count);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_edits_preserve_identity_and_object_is_semantics() -> Result<()> {
        let runtime = rquickjs::Runtime::new()?;
        let context = rquickjs::Context::full(&runtime)?;
        context.with(|ctx| {
            install(&ctx)?;
            let changes: String = ctx.eval(
                r#"
                const rows = Array.from({length: 5000}, (_, id) => ({id}));
                rows[200] = NaN;
                rows[300] = 0;
                const next = rows.slice();
                next[0] = {id: 0};
                next[300] = -0;
                [next[4010], next[4999]] = [rows[4999], rows[4010]];
                JSON.stringify(__inkArrayChanges(rows, next, next.length))
                "#,
            )?;
            assert_eq!(changes, "[0,300,4010,4999]");
            Ok(())
        })
    }

    #[test]
    fn equivalent_wrappers_require_matching_data_properties_and_nested_identity() -> Result<()> {
        let runtime = rquickjs::Runtime::new()?;
        let context = rquickjs::Context::full(&runtime)?;
        context.with(|ctx| {
            install(&ctx)?;
            let matches: String = ctx.eval(
                r#"
                const item = { id: 1 };
                const row = { item, progress: 0 };
                function fail() { throw new Error("unexpected read"); }
                const fresh = [
                    { ...row }, { ...row, progress: -0 }, { ...row, item: {...item} },
                    { item, get progress() { fail() } }, { item }, { ...row, key: "extra" },
                    new Proxy(row, {getPrototypeOf: fail, ownKeys: fail, get: fail}),
                    Object.assign(Object.create(null), row)
                ];
                JSON.stringify(fresh.map(next => __inkSameRecord(row, next)))
                "#,
            )?;
            assert_eq!(matches, "[true,false,false,false,false,false,false,false]");
            Ok(())
        })
    }

    #[test]
    fn unsafe_or_dense_changes_fall_back_without_getters_or_traps() -> Result<()> {
        let runtime = rquickjs::Runtime::new()?;
        let context = rquickjs::Context::full(&runtime)?;
        context.with(|ctx| {
            install(&ctx)?;
            let skipped: bool = ctx.eval(
                r#"
                const rows = Array(1000).fill(1);
                function fail() { throw new Error("unexpected read"); }
                const accessor = Object.defineProperty(rows.slice(), 850, {get: fail});
                const proxy = new Proxy(rows, {get: fail, getOwnPropertyDescriptor: fail});
                const sparse = rows.slice();
                delete sparse[760];
                [accessor, proxy, sparse, Array(1000).fill(2)].every(next =>
                    __inkArrayChanges(rows, next, rows.length) == null)
                "#,
            )?;
            assert!(skipped);
            Ok(())
        })
    }
}
