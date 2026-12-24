#![no_std]
#![no_main]
#[allow(dead_code)]
mod common;
mod power_cycle;
#[panic_handler]
fn on_panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
pub unsafe fn port_out(port: u16, v: u8) {
    core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack, preserves_flags))
}
pub unsafe fn read_byte(a: u64) -> u8 {
    (a as *const u8).read_volatile()
}
pub unsafe fn read32(a: u64) -> u32 {
    (a as *const u32).read_volatile()
}
pub unsafe fn write32(a: u64, v: u32) {
    (a as *mut u32).write_volatile(v)
}
#[no_mangle]
pub extern "efiapi" fn efi_main(h: common::P, st: common::P) -> usize {
    unsafe { power_cycle::run_power_cycle(h, st) }
}
