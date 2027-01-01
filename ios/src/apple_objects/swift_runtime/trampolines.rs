//! AArch64 glue for Swift's calling conventions, which pass values in `x20` and `x22`.
//!
//! Used by `super::heap_object` (destructors), `super::concurrency` and `super::continuations`
//! (cancellation handlers, task resumption, and `swiftasync` entry points).
//!
//! Uses the Rust helpers `ios_swift_task_switch_impl`, `ios_swift_continuation_await_impl`,
//! `ios_swift_task_future_wait_impl`, and `ios_swift_task_completed`.
//!
//! Main parts, in order: the assembly routines and their Rust declarations.
//!
//! Swift passes `self` and a closure's context in `x20` (`swiftself`), and an async
//! function's context in `x22` (`swiftasync`). A resumed async function that can fail
//! receives its error in `x20`.

std::arch::global_asm!(
    // call_with_self(function: x0, value: x1): the value is both `self` and the first argument.
    ".globl ios_swift_call_with_self",
    ".p2align 2",
    "ios_swift_call_with_self:",
    "stp x29, x30, [sp, #-32]!",
    "str x20, [sp, #16]",
    "mov x29, sp",
    "mov x16, x0",
    "mov x0, x1",
    "mov x20, x1",
    "blr x16",
    "ldr x20, [sp, #16]",
    "ldp x29, x30, [sp], #32",
    "ret",
    // call_executor_enqueue(function: x0, job: x1, metadata: x2, witness: x3, self_value: x4).
    // Calls Swift's `Executor.enqueue(_ job: UnownedJob)` witness with `swiftself` in x20.
    ".globl ios_swift_call_executor_enqueue",
    ".p2align 2",
    "ios_swift_call_executor_enqueue:",
    "stp x29, x30, [sp, #-32]!",
    "str x20, [sp, #16]",
    "mov x29, sp",
    "mov x16, x0",
    "mov x0, x1",
    "mov x1, x2",
    "mov x2, x3",
    "mov x20, x4",
    "blr x16",
    "ldr x20, [sp, #16]",
    "ldp x29, x30, [sp], #32",
    "ret",
    // invoke_async(function: x0, argument: x1, context: x2, self_value: x3).
    ".globl ios_swift_invoke_async",
    ".p2align 2",
    "ios_swift_invoke_async:",
    "stp x29, x30, [sp, #-48]!",
    "stp x20, x21, [sp, #16]",
    "str x22, [sp, #32]",
    "mov x29, sp",
    "mov x16, x0",
    "mov x0, x1",
    "mov x22, x2",
    "mov x20, x3",
    "blr x16",
    "ldp x20, x21, [sp, #16]",
    "ldr x22, [sp, #32]",
    "ldp x29, x30, [sp], #48",
    "ret",
    // The last continuation of every task: context in x22, thrown error in x20.
    ".globl ios_swift_task_complete",
    ".p2align 2",
    "ios_swift_task_complete:",
    "mov x0, x20",
    "b ios_swift_task_completed",
    // swift_task_switch(resume_function: x0, executor: x1 and x2), context in x22.
    ".globl ios_swift_task_switch",
    ".p2align 2",
    "ios_swift_task_switch:",
    "stp x29, x30, [sp, #-32]!",
    "str x22, [sp, #16]",
    "mov x29, sp",
    "mov x3, x22",
    "bl ios_swift_task_switch_impl",
    "mov x16, x0",
    "ldr x22, [sp, #16]",
    "ldp x29, x30, [sp], #32",
    "cbz x16, 1f",
    "br x16",
    "1:",
    "ret",
    // swift_continuation_await(), continuation context in x22.
    ".globl ios_swift_continuation_await",
    ".p2align 2",
    "ios_swift_continuation_await:",
    "stp x29, x30, [sp, #-32]!",
    "str x22, [sp, #16]",
    "mov x29, sp",
    "mov x0, x22",
    "bl ios_swift_continuation_await_impl",
    "mov x16, x0",
    "ldr x22, [sp, #16]",
    "ldp x29, x30, [sp], #32",
    "cbz x16, 2f",
    "br x16",
    "2:",
    "ret",
    // swift_task_future_wait(result: x0, task: x1, resume_function: x2, call_context: x3),
    // waiting task's context in x22. The throwing form sets x5.
    ".globl ios_swift_task_future_wait",
    ".p2align 2",
    "ios_swift_task_future_wait:",
    "mov x4, #0",
    "b 3f",
    ".globl ios_swift_task_future_wait_throwing",
    ".p2align 2",
    "ios_swift_task_future_wait_throwing:",
    "mov x4, #1",
    "3:",
    "stp x29, x30, [sp, #-32]!",
    "str x22, [sp, #16]",
    "mov x29, sp",
    "mov x3, x22",
    "bl ios_swift_task_future_wait_impl",
    "ldr x22, [sp, #16]",
    "ldp x29, x30, [sp], #32",
    "cbz x0, 4f",
    // The result is ready: continue at once, with the error (or zero) in x20.
    "mov x20, x1",
    "br x0",
    "4:",
    "ret",
);

extern "C" {
    /// Calls a Swift function that takes `value` as its `self`.
    pub(super) fn ios_swift_call_with_self(function: usize, value: usize);
    /// Calls a Swift `Executor.enqueue(_ job: UnownedJob)` protocol witness.
    pub(super) fn ios_swift_call_executor_enqueue(
        function: usize,
        job: usize,
        self_metadata: usize,
        witness_table: usize,
        self_value: usize,
    );
    /// Runs a `swiftasync` function until it suspends or finishes.
    pub(super) fn ios_swift_invoke_async(function: usize, argument: usize, context: usize, self_value: usize);
    pub(super) fn ios_swift_task_complete();
    pub(super) fn ios_swift_task_switch();
    pub(super) fn ios_swift_continuation_await();
    pub(super) fn ios_swift_task_future_wait();
    pub(super) fn ios_swift_task_future_wait_throwing();
}
