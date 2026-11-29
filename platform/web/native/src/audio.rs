use std::{cell::RefCell, collections::HashMap};

use ink_audio::{AudioFormat, AudioProcessor, LevelProcessor, PitchProcessor};
use ink_core::StateValue;
use serde_json::Value;

thread_local! {
    static PROCESSORS: RefCell<HashMap<u64, Box<dyn AudioProcessor>>> = RefCell::default();
    static MEASUREMENT: RefCell<String> = const { RefCell::new(String::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_audio_activate(controller: f64, pitch: bool, reference_hz: f64) {
    let mut processor: Box<dyn AudioProcessor> = if pitch {
        Box::new(PitchProcessor::new(reference_hz))
    } else {
        Box::new(LevelProcessor::new())
    };
    processor.configure(AudioFormat {
        sample_rate: 48_000,
        channels: 1,
    });
    PROCESSORS.with_borrow_mut(|processors| processors.insert(controller as u64, processor));
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_audio_deactivate(controller: f64) {
    PROCESSORS.with_borrow_mut(|processors| processors.remove(&(controller as u64)));
}

/// Write the measurement's address and byte length to `slot`, valid until the next measurement.
#[unsafe(no_mangle)]
pub extern "C" fn ink_audio_process(
    controller: f64,
    samples: *const i16,
    length: usize,
    slot: *mut u32,
) -> bool {
    let samples = unsafe { std::slice::from_raw_parts(samples, length) };
    let value = PROCESSORS
        .with_borrow_mut(|processors| processors.get_mut(&(controller as u64))?.process(samples));
    let Some(value) = value else { return false };
    MEASUREMENT.with_borrow_mut(|measurement| {
        *measurement = state_json(value).to_string();
        unsafe {
            slot.write(measurement.as_ptr() as u32);
            slot.add(1).write(measurement.len() as u32);
        }
    });
    true
}

fn state_json(value: StateValue) -> Value {
    match value {
        StateValue::Null => Value::Null,
        StateValue::Number(value) => Value::from(value),
        StateValue::Bool(value) => Value::Bool(value),
        StateValue::String(value) => Value::String(value),
        StateValue::List(values) => Value::Array(values.into_iter().map(state_json).collect()),
        StateValue::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, state_json(value)))
                .collect(),
        ),
    }
}
