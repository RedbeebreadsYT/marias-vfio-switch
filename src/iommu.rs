use std::fs;
use std::io;
use std::path::Path;

pub fn count_iommu_groups() -> io::Result<usize> {
    let path = Path::new("/sys/kernel/iommu_groups");
    if !path.exists() {
        return Ok(0);
    }
    let entries = fs::read_dir(path)?;
    let mut count = 0;
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            count += 1;
        }
    }
    Ok(count)
}
