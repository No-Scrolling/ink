use rquickjs::{Ctx, Error, Function, Result, Value, atom::PredefinedAtom, qjs};

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
    ctx.globals()
        .prop("__inkFlatRecord", Function::new(ctx.clone(), flat_record)?)?;
    ctx.globals().set(
        "__inkIsDenseArray",
        Function::new(ctx.clone(), is_dense_array)?,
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
            let second = own_item(ctx, after, b);
            let same = match second {
                Ok(Some(second)) => {
                    let same = qjs::JS_IsSameValue(ctx, first, second);
                    qjs::JS_FreeValue(ctx, second);
                    Ok(same)
                }
                Ok(None) => Ok(false),
                Err(error) => Err(error),
            };
            qjs::JS_FreeValue(ctx, first);
            if !same? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

// The caller must pass a real, non-proxy array from this context.
// A returned value is owned by the caller.
unsafe fn own_item(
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
        let mut names = std::ptr::null_mut();
        let mut count = 0;
        let flags = (qjs::JS_GPN_STRING_MASK | qjs::JS_GPN_SYMBOL_MASK) as i32;
        if qjs::JS_GetOwnPropertyNames(ctx, &mut names, &mut count, object, flags) < 0 {
            return Err(Error::Exception);
        }
        let result = (|| {
            for index in 0..count {
                let atom = (*names.add(index as usize)).atom;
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
        })();
        qjs::JS_FreePropertyEnum(ctx, names, count);
        result
    }
}
