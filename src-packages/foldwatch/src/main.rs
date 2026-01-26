use foldwatch::*;
use std::time::Duration;

fn main() -> notify::Result<()> {
    let mut watcher = Watcher::new(["C:/Dev/Coollab-2.0/res/Nodes"], ["clbnode", "txt"])?;

    loop {
        watcher.poll()?; // manually trigger a scan

        // Then lock the library

        watcher.for_each_event(
            /* added: */
            |path| {
                println!("Added: {:?}", path);
            },
            /* modified: */
            |path| {
                println!("Modified: {:?}", path);
            },
            /* removed: */
            |path| {
                println!("Removed: {:?}", path);
            },
        );

        std::thread::sleep(Duration::from_millis(500));
    }
}
