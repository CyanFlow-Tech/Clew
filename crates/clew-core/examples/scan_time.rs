//! 测量独立新索引的扫描时间。每轮使用新文件，避免覆盖用户的项目索引。
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let root = args.next().expect("需要项目目录");
    let db = args.next().expect("需要新的数据库路径");
    std::fs::File::create_new(&db)?;
    let mut conn = clew_core::store::open(&db)?;
    let stats = clew_core::scan::run::scan_with(&mut conn, &root, false, &mut |_, _, _, _| {})?;
    println!("{stats:?}");
    Ok(())
}
