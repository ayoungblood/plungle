// src/csv.rs

use std::u32;

use serde::Serialize;
use spreadsheet_ods::{WorkBook, Sheet};
use spreadsheet_ods::pt;
use spreadsheet_ods::{format, CellStyle};
use icu_locid::locale;
use crate::*;
use serde_plain;

pub fn write(opt: &Opt, codeplug: &structures::Codeplug, path: &Option<PathBuf>) -> Result<(), Box<dyn Error>> {
    uprintln!(opt, Stderr, THEME.trace, 2, "{}:{}()", file!(), function!());
    let ods_path;
    if path.is_none() {
        return Err("No path provided, cannot write ODS to stdout".into());
    } else {
        ods_path = path.clone().unwrap().clone();
    }
    let mut workbook = WorkBook::new(locale!("en_US"));

    // create formats
    // integer format (zero decimal places)
    let integer_format = format::create_number_format_fixed("integer", 0, false);
    let integer_format_ref = workbook.add_number_format(integer_format);
    let integer_style = CellStyle::new("integer_style", &integer_format_ref);
    let integer_style_ref = workbook.add_cellstyle(integer_style);
    // frequency format (five decimal places)
    let frequency_format = format::create_number_format_fixed("frequency", 5, false);
    let frequency_format_ref = workbook.add_number_format(frequency_format);
    let frequency_style = CellStyle::new("frequency_style", &frequency_format_ref);
    let frequency_style_ref = workbook.add_cellstyle(frequency_style);

    // create a channels sheet
    let mut channels_sheet = Sheet::new("Channels");
    // build the header
    // common fields
    channels_sheet.set_value(0, 0, "index");
    channels_sheet.set_col_width(0, pt!(32));
    channels_sheet.set_value(0, 1, "name");
    channels_sheet.set_col_width(1, pt!(128));
    channels_sheet.set_value(0, 2, "mode");
    channels_sheet.set_col_width(2, pt!(32));
    channels_sheet.set_value(0, 3, "RX frequency");
    channels_sheet.set_value(0, 4, "TX frequency");
    channels_sheet.set_value(0, 5, "RXO");
    channels_sheet.set_value(0, 6, "TOT");
    channels_sheet.set_value(0, 7, "Power");
    // write the channels
    for (ii, channel) in codeplug.channels.iter().enumerate() {
        let row = ii as u32 + 1;
        //channels_sheet.set_value(row, 0, channel.index as f64);
        channels_sheet.set_styled_value(row, 0, channel.index as u32, &integer_style_ref);
        channels_sheet.set_value(row, 1, channel.name.clone());
        channels_sheet.set_value(row, 2, serde_plain::to_string(&channel.mode)?);
        channels_sheet.set_styled_value(row, 3, channel.frequency_rx.mhz(), &frequency_style_ref);
        channels_sheet.set_styled_value(row, 4, channel.frequency_tx.mhz(), &frequency_style_ref);
        channels_sheet.set_value(row, 5, channel.rx_only);
        channels_sheet.set_value(row, 6, "");
        channels_sheet.set_value(row, 7, "");

    }
    workbook.push_sheet(channels_sheet);

    // create a zones sheet
    let mut zones_sheet = Sheet::new("Zones");
    // build the header
    zones_sheet.set_value(0, 0, "index");
    zones_sheet.set_col_width(0, pt!(32));
    zones_sheet.set_value(0, 1, "name");
    zones_sheet.set_value(0, 2, "channels");
    zones_sheet.set_col_width(2, pt!(256));
    // write the zones
    for (ii, zone) in codeplug.zones.iter().enumerate() {
        zones_sheet.set_value(ii as u32 + 1, 0, zone.index.to_string());
        zones_sheet.set_value(ii as u32 + 1, 1, zone.name.clone());
        zones_sheet.set_value(ii as u32 + 1, 2, zone.channels.join(", "));
    }
    workbook.push_sheet(zones_sheet);

    // create a scanlists sheet
    let mut scanlists_sheet = Sheet::new("Scanlists");
    // build the header
    scanlists_sheet.set_value(0, 0, "index");
    scanlists_sheet.set_col_width(0, pt!(32));
    scanlists_sheet.set_value(0, 1, "name");
    scanlists_sheet.set_value(0, 2, "channels");
    scanlists_sheet.set_col_width(2, pt!(256));
    // write the scanlists
    for (ii, scanlist) in codeplug.scanlists.iter().enumerate() {
        scanlists_sheet.set_value(ii as u32 + 1, 0, scanlist.index.to_string());
        scanlists_sheet.set_value(ii as u32 + 1, 1, scanlist.name.clone());
        scanlists_sheet.set_value(ii as u32 + 1, 2, scanlist.channels.join(", "));
    }
    workbook.push_sheet(scanlists_sheet);

    // create a talkgroups sheet
    let mut talkgroups_sheet = Sheet::new("DMR Talkgroups");
    // build the header
    talkgroups_sheet.set_value(0, 0, "index");
    talkgroups_sheet.set_col_width(0, pt!(32));
    talkgroups_sheet.set_value(0, 1, "id");
    talkgroups_sheet.set_value(0, 2, "name");
    talkgroups_sheet.set_value(0, 3, "call_type");
    talkgroups_sheet.set_value(0, 4, "alert");
    // write the talkgroups
    for (ii, talkgroup) in codeplug.talkgroups.iter().enumerate() {
        talkgroups_sheet.set_value(ii as u32 + 1, 0, talkgroup.index.to_string());
        talkgroups_sheet.set_value(ii as u32 + 1, 1, talkgroup.id.to_string());
        talkgroups_sheet.set_value(ii as u32 + 1, 2, talkgroup.name.clone());
        talkgroups_sheet.set_value(ii as u32 + 1, 3, serde_plain::to_string(&talkgroup.call_type)?);
        talkgroups_sheet.set_value(ii as u32 + 1, 4, talkgroup.alert.clone());
    }
    workbook.push_sheet(talkgroups_sheet);

    // create a talkgroup lists sheet
    let mut talkgroup_lists_sheet = Sheet::new("DMR Talkgroup Lists");
    // build the header
    talkgroup_lists_sheet.set_value(0, 0, "index");
    talkgroup_lists_sheet.set_col_width(0, pt!(32));
    talkgroup_lists_sheet.set_value(0, 1, "name");
    talkgroup_lists_sheet.set_value(0, 2, "talkgroups");
    talkgroup_lists_sheet.set_col_width(2, pt!(256));
    // write the talkgroup lists
    for (ii, talkgroup_list) in codeplug.talkgroup_lists.iter().enumerate() {
        talkgroup_lists_sheet.set_value(ii as u32 + 1, 0, talkgroup_list.index.to_string());
        talkgroup_lists_sheet.set_value(ii as u32 + 1, 1, talkgroup_list.name.clone());
        let talkgroup_names = talkgroup_list.talkgroups.iter()
            .map(|talkgroup| talkgroup.name.clone())
            .collect::<Vec<String>>()
            .join(", ");
        talkgroup_lists_sheet.set_value(ii as u32 + 1, 2, talkgroup_names);
    }
    workbook.push_sheet(talkgroup_lists_sheet);



    // Write the workbook to the specified path
    spreadsheet_ods::write_ods(&mut workbook, &ods_path).unwrap();
    uprintln!(opt, Stderr, THEME.info, None, "Workbook written to {}", ods_path.display());
    Ok(())
}
