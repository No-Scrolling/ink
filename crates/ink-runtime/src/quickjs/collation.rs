use rquickjs::{Ctx, Error, Function, Result, Value, qjs};

use super::answer;
use crate::{collation::{Text, compare, describe, open}, locale::ask};

pub(super) fn install<'js>(ctx: &Ctx<'js>) -> Result<()> {
    let global = ctx.globals();
    global.set("__inkLocale", Function::new(ctx.clone(), |ctx: Ctx<'js>, question: u32, tag: String| answer(&ctx, ask(question, &tag)))?)?;
    global.set("__inkCollator", Function::new(ctx.clone(), |tag: String| open(&tag))?)?;
    global.set("__inkCompare", Function::new(ctx.clone(), compare_values)?)?;
    global.set("__inkOrders", Function::new(ctx.clone(), |ctx: Ctx<'js>, tag: String| answer(&ctx, describe(&tag)))?)
}

fn compare_values(collator: u32, a: Value<'_>, b: Value<'_>) -> Result<i32> {
    let (a, b) = (Units::of(&a)?, Units::of(&b)?);
    Ok(compare(collator, a.text(), b.text()) as i32)
}

/// The text of a value, which QuickJS lends or copies.
struct Units<'a, 'js>(&'a Value<'js>, *const u16, usize);

impl<'a, 'js> Units<'a, 'js> {
    fn of(value: &'a Value<'js>) -> Result<Self> {
        let mut length = 0;
        let units = unsafe {
            qjs::JS_ToCStringLenUTF16(value.ctx().as_raw().as_ptr(), &mut length, value.as_raw())
        };
        if units.is_null() { Err(Error::Exception) } else { Ok(Self(value, units, length as usize)) }
    }

    fn text(&self) -> Text<'_> {
        Text::Wide(unsafe { std::slice::from_raw_parts(self.1, self.2) })
    }
}

impl Drop for Units<'_, '_> {
    fn drop(&mut self) {
        unsafe { qjs::JS_FreeCStringUTF16(self.0.ctx().as_raw().as_ptr(), self.1) }
    }
}
