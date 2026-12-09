//! `skbd scan`: a sweep of GitHub and Linear, or a refetch of one task.

use skbd_store::store::Store;

/// `skbd scan <args>`.
pub fn run(args: &[String]) -> i32 {
    let out = skbd_ops::scan::run_quietly(&Store::open(), args);
    print!("{}", out.stdout);
    eprint!("{}", out.stderr);
    out.code
}
