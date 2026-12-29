fn main(){ for c in gridcraft_engine::command_specs(){ println!("{}\t{}\t{}\t{}",c.id,c.label,c.shortcut.unwrap_or(""),c.params);} }
