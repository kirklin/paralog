use chrono::{DateTime, Local, Offset as _, Utc};
use chrono_tz::Tz;
use gpui::App;

use crate::i18n::{Locale, locale};

/// What people call a time zone and the city it is picked by, in each language.
struct Named {
    id: &'static str,
    zh: [&'static str; 2],
    en: [&'static str; 2],
}

/// The time zones to pick from, at least one for every offset people live at.
const NAMED: &[Named] = &[
    Named {
        id: "Pacific/Pago_Pago",
        zh: ["萨摩亚时间", "帕果帕果"],
        en: ["Samoa Time", "Pago Pago"],
    },
    Named {
        id: "Pacific/Honolulu",
        zh: ["夏威夷-阿留申时间", "檀香山"],
        en: ["Hawaii-Aleutian Time", "Honolulu"],
    },
    Named {
        id: "America/Anchorage",
        zh: ["阿拉斯加时间", "安克雷奇"],
        en: ["Alaska Time", "Anchorage"],
    },
    Named {
        id: "America/Los_Angeles",
        zh: ["北美太平洋时间", "洛杉矶"],
        en: ["Pacific Time", "Los Angeles"],
    },
    Named {
        id: "America/Vancouver",
        zh: ["北美太平洋时间", "温哥华"],
        en: ["Pacific Time", "Vancouver"],
    },
    Named {
        id: "America/Denver",
        zh: ["北美山区时间", "丹佛"],
        en: ["Mountain Time", "Denver"],
    },
    Named {
        id: "America/Phoenix",
        zh: ["北美山区时间", "凤凰城"],
        en: ["Mountain Time", "Phoenix"],
    },
    Named {
        id: "America/Chicago",
        zh: ["北美中部时间", "芝加哥"],
        en: ["Central Time", "Chicago"],
    },
    Named {
        id: "America/Mexico_City",
        zh: ["北美中部时间", "墨西哥城"],
        en: ["Central Time", "Mexico City"],
    },
    Named {
        id: "America/New_York",
        zh: ["北美东部时间", "纽约"],
        en: ["Eastern Time", "New York"],
    },
    Named {
        id: "America/Toronto",
        zh: ["北美东部时间", "多伦多"],
        en: ["Eastern Time", "Toronto"],
    },
    Named {
        id: "America/Bogota",
        zh: ["哥伦比亚时间", "波哥大"],
        en: ["Colombia Time", "Bogotá"],
    },
    Named {
        id: "America/Lima",
        zh: ["秘鲁时间", "利马"],
        en: ["Peru Time", "Lima"],
    },
    Named {
        id: "America/Halifax",
        zh: ["大西洋时间", "哈利法克斯"],
        en: ["Atlantic Time", "Halifax"],
    },
    Named {
        id: "America/Caracas",
        zh: ["委内瑞拉时间", "加拉加斯"],
        en: ["Venezuela Time", "Caracas"],
    },
    Named {
        id: "America/Santiago",
        zh: ["智利时间", "圣地亚哥"],
        en: ["Chile Time", "Santiago"],
    },
    Named {
        id: "America/St_Johns",
        zh: ["纽芬兰时间", "圣约翰斯"],
        en: ["Newfoundland Time", "St. John’s"],
    },
    Named {
        id: "America/Sao_Paulo",
        zh: ["巴西利亚时间", "圣保罗"],
        en: ["Brasilia Time", "São Paulo"],
    },
    Named {
        id: "America/Argentina/Buenos_Aires",
        zh: ["阿根廷时间", "布宜诺斯艾利斯"],
        en: ["Argentina Time", "Buenos Aires"],
    },
    Named {
        id: "Atlantic/South_Georgia",
        zh: ["南乔治亚岛时间", "南乔治亚岛"],
        en: ["South Georgia Time", "South Georgia"],
    },
    Named {
        id: "Atlantic/Azores",
        zh: ["亚速尔群岛时间", "亚速尔群岛"],
        en: ["Azores Time", "Azores"],
    },
    Named {
        id: "Atlantic/Cape_Verde",
        zh: ["佛得角时间", "佛得角"],
        en: ["Cape Verde Time", "Cape Verde"],
    },
    Named {
        id: "UTC",
        zh: ["协调世界时", ""],
        en: ["Coordinated Universal Time", ""],
    },
    Named {
        id: "Europe/London",
        zh: ["英国时间", "伦敦"],
        en: ["UK Time", "London"],
    },
    Named {
        id: "Europe/Dublin",
        zh: ["爱尔兰时间", "都柏林"],
        en: ["Irish Time", "Dublin"],
    },
    Named {
        id: "Europe/Lisbon",
        zh: ["西欧时间", "里斯本"],
        en: ["Western European Time", "Lisbon"],
    },
    Named {
        id: "Africa/Accra",
        zh: ["格林尼治标准时间", "阿克拉"],
        en: ["Greenwich Mean Time", "Accra"],
    },
    Named {
        id: "Europe/Paris",
        zh: ["中欧时间", "巴黎"],
        en: ["Central European Time", "Paris"],
    },
    Named {
        id: "Europe/Berlin",
        zh: ["中欧时间", "柏林"],
        en: ["Central European Time", "Berlin"],
    },
    Named {
        id: "Europe/Amsterdam",
        zh: ["中欧时间", "阿姆斯特丹"],
        en: ["Central European Time", "Amsterdam"],
    },
    Named {
        id: "Europe/Brussels",
        zh: ["中欧时间", "布鲁塞尔"],
        en: ["Central European Time", "Brussels"],
    },
    Named {
        id: "Europe/Madrid",
        zh: ["中欧时间", "马德里"],
        en: ["Central European Time", "Madrid"],
    },
    Named {
        id: "Europe/Rome",
        zh: ["中欧时间", "罗马"],
        en: ["Central European Time", "Rome"],
    },
    Named {
        id: "Europe/Zurich",
        zh: ["中欧时间", "苏黎世"],
        en: ["Central European Time", "Zurich"],
    },
    Named {
        id: "Europe/Vienna",
        zh: ["中欧时间", "维也纳"],
        en: ["Central European Time", "Vienna"],
    },
    Named {
        id: "Europe/Stockholm",
        zh: ["中欧时间", "斯德哥尔摩"],
        en: ["Central European Time", "Stockholm"],
    },
    Named {
        id: "Europe/Warsaw",
        zh: ["中欧时间", "华沙"],
        en: ["Central European Time", "Warsaw"],
    },
    Named {
        id: "Africa/Lagos",
        zh: ["西部非洲时间", "拉各斯"],
        en: ["West Africa Time", "Lagos"],
    },
    Named {
        id: "Europe/Athens",
        zh: ["东欧时间", "雅典"],
        en: ["Eastern European Time", "Athens"],
    },
    Named {
        id: "Europe/Helsinki",
        zh: ["东欧时间", "赫尔辛基"],
        en: ["Eastern European Time", "Helsinki"],
    },
    Named {
        id: "Europe/Kyiv",
        zh: ["东欧时间", "基辅"],
        en: ["Eastern European Time", "Kyiv"],
    },
    Named {
        id: "Africa/Cairo",
        zh: ["东欧时间", "开罗"],
        en: ["Eastern European Time", "Cairo"],
    },
    Named {
        id: "Africa/Johannesburg",
        zh: ["南非标准时间", "约翰内斯堡"],
        en: ["South Africa Standard Time", "Johannesburg"],
    },
    Named {
        id: "Asia/Jerusalem",
        zh: ["以色列时间", "耶路撒冷"],
        en: ["Israel Time", "Jerusalem"],
    },
    Named {
        id: "Europe/Istanbul",
        zh: ["土耳其时间", "伊斯坦布尔"],
        en: ["Turkey Time", "Istanbul"],
    },
    Named {
        id: "Europe/Moscow",
        zh: ["莫斯科时间", "莫斯科"],
        en: ["Moscow Time", "Moscow"],
    },
    Named {
        id: "Asia/Riyadh",
        zh: ["阿拉伯时间", "利雅得"],
        en: ["Arabian Time", "Riyadh"],
    },
    Named {
        id: "Africa/Nairobi",
        zh: ["东部非洲时间", "内罗毕"],
        en: ["East Africa Time", "Nairobi"],
    },
    Named {
        id: "Asia/Tehran",
        zh: ["伊朗时间", "德黑兰"],
        en: ["Iran Time", "Tehran"],
    },
    Named {
        id: "Asia/Dubai",
        zh: ["海湾标准时间", "迪拜"],
        en: ["Gulf Standard Time", "Dubai"],
    },
    Named {
        id: "Asia/Kabul",
        zh: ["阿富汗时间", "喀布尔"],
        en: ["Afghanistan Time", "Kabul"],
    },
    Named {
        id: "Asia/Karachi",
        zh: ["巴基斯坦时间", "卡拉奇"],
        en: ["Pakistan Time", "Karachi"],
    },
    Named {
        id: "Asia/Tashkent",
        zh: ["乌兹别克斯坦时间", "塔什干"],
        en: ["Uzbekistan Time", "Tashkent"],
    },
    Named {
        id: "Asia/Almaty",
        zh: ["哈萨克斯坦时间", "阿拉木图"],
        en: ["Kazakhstan Time", "Almaty"],
    },
    Named {
        id: "Asia/Kolkata",
        zh: ["印度时间", "新德里"],
        en: ["India Standard Time", "New Delhi"],
    },
    Named {
        id: "Asia/Kathmandu",
        zh: ["尼泊尔时间", "加德满都"],
        en: ["Nepal Time", "Kathmandu"],
    },
    Named {
        id: "Asia/Dhaka",
        zh: ["孟加拉时间", "达卡"],
        en: ["Bangladesh Time", "Dhaka"],
    },
    Named {
        id: "Asia/Yangon",
        zh: ["缅甸时间", "仰光"],
        en: ["Myanmar Time", "Yangon"],
    },
    Named {
        id: "Asia/Bangkok",
        zh: ["印度支那时间", "曼谷"],
        en: ["Indochina Time", "Bangkok"],
    },
    Named {
        id: "Asia/Ho_Chi_Minh",
        zh: ["印度支那时间", "胡志明市"],
        en: ["Indochina Time", "Ho Chi Minh City"],
    },
    Named {
        id: "Asia/Jakarta",
        zh: ["印度尼西亚西部时间", "雅加达"],
        en: ["Western Indonesia Time", "Jakarta"],
    },
    Named {
        id: "Asia/Shanghai",
        zh: ["中国标准时间", "北京"],
        en: ["China Standard Time", "Beijing"],
    },
    Named {
        id: "Asia/Hong_Kong",
        zh: ["香港时间", "香港"],
        en: ["Hong Kong Time", "Hong Kong"],
    },
    Named {
        id: "Asia/Taipei",
        zh: ["台北时间", "台北"],
        en: ["Taipei Time", "Taipei"],
    },
    Named {
        id: "Asia/Singapore",
        zh: ["新加坡标准时间", "新加坡"],
        en: ["Singapore Standard Time", "Singapore"],
    },
    Named {
        id: "Asia/Kuala_Lumpur",
        zh: ["马来西亚时间", "吉隆坡"],
        en: ["Malaysia Time", "Kuala Lumpur"],
    },
    Named {
        id: "Asia/Manila",
        zh: ["菲律宾时间", "马尼拉"],
        en: ["Philippine Time", "Manila"],
    },
    Named {
        id: "Asia/Ulaanbaatar",
        zh: ["乌兰巴托时间", "乌兰巴托"],
        en: ["Ulaanbaatar Time", "Ulaanbaatar"],
    },
    Named {
        id: "Australia/Perth",
        zh: ["澳大利亚西部时间", "珀斯"],
        en: ["Australian Western Time", "Perth"],
    },
    Named {
        id: "Asia/Seoul",
        zh: ["韩国时间", "首尔"],
        en: ["Korean Time", "Seoul"],
    },
    Named {
        id: "Asia/Tokyo",
        zh: ["日本时间", "东京"],
        en: ["Japan Time", "Tokyo"],
    },
    Named {
        id: "Australia/Darwin",
        zh: ["澳大利亚中部时间", "达尔文"],
        en: ["Australian Central Time", "Darwin"],
    },
    Named {
        id: "Australia/Adelaide",
        zh: ["澳大利亚中部时间", "阿德莱德"],
        en: ["Australian Central Time", "Adelaide"],
    },
    Named {
        id: "Australia/Brisbane",
        zh: ["澳大利亚东部时间", "布里斯班"],
        en: ["Australian Eastern Time", "Brisbane"],
    },
    Named {
        id: "Australia/Sydney",
        zh: ["澳大利亚东部时间", "悉尼"],
        en: ["Australian Eastern Time", "Sydney"],
    },
    Named {
        id: "Australia/Melbourne",
        zh: ["澳大利亚东部时间", "墨尔本"],
        en: ["Australian Eastern Time", "Melbourne"],
    },
    Named {
        id: "Pacific/Guam",
        zh: ["查莫罗时间", "关岛"],
        en: ["Chamorro Standard Time", "Guam"],
    },
    Named {
        id: "Asia/Vladivostok",
        zh: ["符拉迪沃斯托克时间", "符拉迪沃斯托克"],
        en: ["Vladivostok Time", "Vladivostok"],
    },
    Named {
        id: "Pacific/Noumea",
        zh: ["新喀里多尼亚时间", "努美阿"],
        en: ["New Caledonia Time", "Nouméa"],
    },
    Named {
        id: "Asia/Magadan",
        zh: ["马加丹时间", "马加丹"],
        en: ["Magadan Time", "Magadan"],
    },
    Named {
        id: "Pacific/Auckland",
        zh: ["新西兰时间", "奥克兰"],
        en: ["New Zealand Time", "Auckland"],
    },
    Named {
        id: "Pacific/Fiji",
        zh: ["斐济时间", "苏瓦"],
        en: ["Fiji Time", "Suva"],
    },
    Named {
        id: "Pacific/Tongatapu",
        zh: ["汤加时间", "努库阿洛法"],
        en: ["Tonga Time", "Nukuʻalofa"],
    },
    Named {
        id: "Pacific/Kiritimati",
        zh: ["莱恩群岛时间", "基里蒂马蒂"],
        en: ["Line Islands Time", "Kiritimati"],
    },
];

/// The name and city of `zone` in the interface language, when it is one of `NAMED`.
fn names(zone: Tz) -> Option<[&'static str; 2]> {
    NAMED
        .iter()
        .find(|named| named.id == zone.name())
        .map(|named| match locale() {
            Locale::ZhCn => named.zh,
            Locale::En => named.en,
        })
}

/// The time zone the system is set to now, which follows the computer as it travels.
pub fn device() -> Tz {
    let id = iana_time_zone::get_timezone().expect("the system names its time zone");
    id.parse()
        .unwrap_or_else(|_| panic!("the system's time zone {id} is in the IANA database"))
}

/// The zones to pick from, the device's own among them, from west to east by their offsets
/// at `now`.
pub fn choices(now: DateTime<Utc>) -> Vec<Tz> {
    let mut zones: Vec<Tz> = NAMED
        .iter()
        .map(|named| {
            named
                .id
                .parse()
                .expect("every named zone is in the IANA database")
        })
        .collect();
    let device = device();
    if !zones.contains(&device) {
        zones.push(device);
    }
    zones.sort_by_key(|zone| offset_seconds(*zone, now));
    zones
}

/// How far `zone` is ahead of UTC at `now`, in seconds.
pub fn offset_seconds<Z: chrono::TimeZone>(zone: Z, now: DateTime<Utc>) -> i32 {
    zone.offset_from_utc_datetime(&now.naive_utc())
        .fix()
        .local_minus_utc()
}

/// The zone as its offset at `now` and its name: `(GMT+08:00) 中国标准时间 - 北京`.
pub fn label(zone: Tz, now: DateTime<Utc>) -> String {
    let offset = offset_seconds(zone, now);
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.unsigned_abs() / 60;
    format!(
        "(GMT{sign}{:02}:{:02}) {}",
        minutes / 60,
        minutes % 60,
        name(zone)
    )
}

/// The zone by its name and city, `中国标准时间 - 北京`, or by its IANA name when it has
/// no other.
pub fn name(zone: Tz) -> String {
    match names(zone) {
        Some([name, ""]) => name.to_owned(),
        Some([name, city]) => format!("{name} - {city}"),
        None => zone.name().to_owned(),
    }
}

/// The few words that tell the zone's times apart from the device's: the city it is
/// picked by, `北京`.
pub fn city(zone: Tz) -> String {
    match names(zone) {
        Some([_, city]) if !city.is_empty() => city.to_owned(),
        _ => {
            let id = zone.name();
            id.rsplit('/').next().unwrap_or(id).replace('_', " ")
        }
    }
}

/// The secondary time zone, while its clocks read differently from the device's: at home
/// it shows nowhere, and once the computer travels its times show beside the device's.
pub fn secondary(cx: &App) -> Option<Tz> {
    let zone = crate::settings::get(cx).secondary_time_zone?;
    let now = Utc::now();
    (offset_seconds(zone, now) != offset_seconds(Local, now)).then_some(zone)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone as _;

    use super::*;
    use crate::i18n::{LANGUAGE_LOCK, set_locale};

    #[test]
    fn every_named_zone_is_known() {
        for named in NAMED {
            assert!(named.id.parse::<Tz>().is_ok(), "{} is unknown", named.id);
        }
    }

    #[test]
    fn labels_follow_daylight_saving() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
        set_locale(Locale::ZhCn);
        let winter = Utc.with_ymd_and_hms(2026, 1, 15, 0, 0, 0).unwrap();
        let summer = Utc.with_ymd_and_hms(2026, 7, 15, 0, 0, 0).unwrap();
        let new_york: Tz = "America/New_York".parse().unwrap();
        let kathmandu: Tz = "Asia/Kathmandu".parse().unwrap();
        assert_eq!(label(new_york, winter), "(GMT-05:00) 北美东部时间 - 纽约");
        assert_eq!(label(new_york, summer), "(GMT-04:00) 北美东部时间 - 纽约");
        assert_eq!(
            label(kathmandu, winter),
            "(GMT+05:45) 尼泊尔时间 - 加德满都"
        );
        assert_eq!(label(Tz::UTC, winter), "(GMT+00:00) 协调世界时");
        assert_eq!(city(Tz::UTC), "UTC");
        let unnamed: Tz = "America/Indiana/Indianapolis".parse().unwrap();
        assert_eq!(
            label(unnamed, winter),
            "(GMT-05:00) America/Indiana/Indianapolis"
        );
        assert_eq!(city(unnamed), "Indianapolis");
        set_locale(Locale::En);
        assert_eq!(
            label(new_york, winter),
            "(GMT-05:00) Eastern Time - New York"
        );
        assert_eq!(city(new_york), "New York");
        set_locale(Locale::ZhCn);
    }
}
