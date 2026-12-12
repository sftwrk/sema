//! Bounded Metal device, pipeline, shared-buffer and command ownership.
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use metal::foreign_types::{ForeignType, ForeignTypeRef};
use metal::objc::rc::autoreleasepool;
use metal::objc::runtime::{Object, Sel};
use metal::objc::Message;
use metal::{
    Buffer, CommandQueue, CompileOptions, ComputePipelineState, Device, MTLCommandBufferStatus,
    MTLResourceOptions, MTLSize,
};

use super::{source, BatchResult, KernelError, Program};

const MAX_CACHED_PIPELINES: usize = 16;
struct Plan {
    device: Device,
    queue: CommandQueue,
    pipeline: ComputePipelineState,
    input: Option<Buffer>,
    output: Option<Buffer>,
}
static PLANS: LazyLock<Mutex<BTreeMap<String, Plan>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

fn backend(message: impl Into<String>) -> KernelError {
    KernelError::Backend {
        msg: message.into(),
    }
}

fn allocate_buffer(device: &metal::DeviceRef, bytes: u64) -> Result<Buffer, KernelError> {
    // metal0.29's convenience allocator assumes non-null. Check the nullable
    // Cocoa result before constructing an owning Rust foreign object.
    let pointer = unsafe {
        device.send_message::<_, *mut metal::MTLBuffer>(
            Sel::register("newBufferWithLength:options:"),
            (bytes, MTLResourceOptions::StorageModeShared),
        )
    }
    .map_err(|error| backend(error.to_string()))?;
    if pointer.is_null() {
        return Err(backend("Metal shared-buffer allocation failed"));
    }
    Ok(unsafe { Buffer::from_ptr(pointer) })
}

pub(super) fn execute(
    program: &Program,
    input: &[f32],
    rows: usize,
    output_len: usize,
) -> Result<BatchResult, KernelError> {
    autoreleasepool(|| execute_in_pool(program, input, rows, output_len))
}

fn execute_in_pool(
    program: &Program,
    input: &[f32],
    rows: usize,
    output_len: usize,
) -> Result<BatchResult, KernelError> {
    let start = Instant::now();
    let key = format!("metal-f32-v1:{}", program.semantic_hash());
    let mut plans = PLANS
        .lock()
        .map_err(|_| backend("Metal kernel cache lock poisoned"))?;
    if !plans.contains_key(&key) {
        if plans.len() >= MAX_CACHED_PIPELINES {
            return Err(backend(
                "Metal kernel cache limit reached; no unbounded pipeline allocation",
            ));
        }
        let code = source(program)?;
        let device = Device::system_default()
            .ok_or_else(|| backend("no Metal device available; no CPU fallback"))?;
        let options = CompileOptions::new();
        options.set_fast_math_enabled(false);
        let library = device
            .new_library_with_source(&code, &options)
            .map_err(backend)?;
        let function = library
            .get_function("equation_batch", None)
            .map_err(backend)?;
        let pipeline = device
            .new_compute_pipeline_state_with_function(&function)
            .map_err(backend)?;
        let queue_pointer = unsafe {
            device.send_message::<_, *mut metal::MTLCommandQueue>(
                Sel::register("newCommandQueue"),
                (),
            )
        }
        .map_err(|error| backend(error.to_string()))?;
        if queue_pointer.is_null() {
            return Err(backend("Metal command queue allocation failed"));
        }
        let queue = unsafe { CommandQueue::from_ptr(queue_pointer) };
        plans.insert(
            key.clone(),
            Plan {
                device,
                queue,
                pipeline,
                input: None,
                output: None,
            },
        );
    }
    let plan = plans
        .get_mut(&key)
        .ok_or_else(|| backend("Metal kernel cache lost the pipeline it just inserted"))?;
    let input_bytes = std::mem::size_of_val(input) as u64;
    let output_bytes = (output_len * std::mem::size_of::<f32>()) as u64;
    if input_bytes.max(output_bytes) > plan.device.max_buffer_length() {
        return Err(backend("Metal batch exceeds device buffer length"));
    }
    let input_buffer: &Buffer = match plan.input.take() {
        Some(buffer) if buffer.length() >= input_bytes => plan.input.insert(buffer),
        _ => plan
            .input
            .insert(allocate_buffer(&plan.device, input_bytes)?),
    };
    let output_buffer: &Buffer = match plan.output.take() {
        Some(buffer) if buffer.length() >= output_bytes => plan.output.insert(buffer),
        _ => plan
            .output
            .insert(allocate_buffer(&plan.device, output_bytes)?),
    };
    // SAFETY: shared storage has checked sufficient capacity; the cache lock
    // owns both buffers until this synchronous command completes/readback ends.
    unsafe {
        std::ptr::copy_nonoverlapping(
            input.as_ptr(),
            input_buffer.contents().cast::<f32>(),
            input.len(),
        );
    }
    let command_pointer = unsafe {
        plan.queue
            .send_message::<_, *mut metal::MTLCommandBuffer>(Sel::register("commandBuffer"), ())
    }
    .map_err(|error| backend(error.to_string()))?;
    if command_pointer.is_null() {
        return Err(backend("Metal command-buffer allocation failed"));
    }
    let command = unsafe { metal::CommandBufferRef::from_ptr(command_pointer) };
    let encoder_pointer = unsafe {
        command.send_message::<_, *mut metal::MTLComputeCommandEncoder>(
            Sel::register("computeCommandEncoder"),
            (),
        )
    }
    .map_err(|error| backend(error.to_string()))?;
    if encoder_pointer.is_null() {
        return Err(backend("Metal compute-encoder allocation failed"));
    }
    let encoder = unsafe { metal::ComputeCommandEncoderRef::from_ptr(encoder_pointer) };
    encoder.set_compute_pipeline_state(&plan.pipeline);
    encoder.set_buffer(0, Some(input_buffer), 0);
    encoder.set_buffer(1, Some(output_buffer), 0);
    let group = plan
        .pipeline
        .thread_execution_width()
        .min(plan.pipeline.max_total_threads_per_threadgroup());
    encoder.dispatch_threads(MTLSize::new(rows as u64, 1, 1), MTLSize::new(group, 1, 1));
    encoder.end_encoding();
    command.commit();
    command.wait_until_completed();
    if command.status() != MTLCommandBufferStatus::Completed {
        let error = unsafe { command.send_message::<_, *mut Object>(Sel::register("error"), ()) }
            .map_err(|error| backend(error.to_string()))?;
        let code = if error.is_null() {
            None
        } else {
            Some(
                unsafe { (&*error).send_message::<_, i64>(Sel::register("code"), ()) }
                    .map_err(|error| backend(error.to_string()))?,
            )
        };
        return Err(backend(format!(
            "Metal command did not complete: {:?}; native_error_code={code:?}",
            command.status()
        )));
    }
    let gpu_start = unsafe { command.send_message::<_, f64>(Sel::register("GPUStartTime"), ()) }
        .map_err(|error| backend(error.to_string()))?;
    let gpu_end = unsafe { command.send_message::<_, f64>(Sel::register("GPUEndTime"), ()) }
        .map_err(|error| backend(error.to_string()))?;
    let gpu_seconds =
        (gpu_start.is_finite() && gpu_end.is_finite() && gpu_end >= gpu_start && gpu_start > 0.0)
            .then_some(gpu_end - gpu_start);
    // SAFETY: completed command, initialized f32 outputs and checked buffer extent.
    let values =
        unsafe { std::slice::from_raw_parts(output_buffer.contents().cast::<f32>(), output_len) }
            .to_vec();
    if values.iter().any(|value| !value.is_finite()) {
        return Err(backend("Metal f32 equation produced a nonfinite result"));
    }
    Ok(BatchResult {
        values,
        columns: program.outputs.len(),
        device: plan.device.name().to_owned(),
        wall_seconds: start.elapsed().as_secs_f64(),
        gpu_seconds,
        buffer_bytes: input_buffer.length() + output_buffer.length(),
        device_allocated_bytes: plan.device.current_allocated_size(),
        recommended_working_set_bytes: plan.device.recommended_max_working_set_size(),
    })
}
