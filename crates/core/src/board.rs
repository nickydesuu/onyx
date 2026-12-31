//! The cards of the launcher and how they share the space: a grid of six
//! columns where nothing overlaps and nothing floats.

use crate::lang::tr;
use serde::{Deserialize, Serialize};

pub const COLUMNS: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Widget {
    Clock,
    Analog,
    Date,
    Calendar,
    Countdown,
    Weather,
    Forecast,
    Sun,
    Music,
    Volume,
    /// Processor, memory and disk together.
    System,
    Cpu,
    Memory,
    Disk,
    Network,
    Battery,
    Uptime,
    Folders,
    Tools,
    Themes,
    Note,
    Photo,
}

impl Widget {
    pub const ALL: [Self; 22] = [
        Self::Clock,
        Self::Analog,
        Self::Date,
        Self::Calendar,
        Self::Countdown,
        Self::Weather,
        Self::Forecast,
        Self::Sun,
        Self::Music,
        Self::Volume,
        Self::System,
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Network,
        Self::Battery,
        Self::Uptime,
        Self::Folders,
        Self::Tools,
        Self::Themes,
        Self::Note,
        Self::Photo,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Clock => tr("Hora", "Time"),
            Self::Analog => tr("Reloj de agujas", "Analog clock"),
            Self::Date => tr("Día", "Day"),
            Self::Calendar => tr("Calendario", "Calendar"),
            Self::Countdown => tr("Cuenta atrás", "Countdown"),
            Self::Weather => tr("El tiempo", "Weather"),
            Self::Forecast => tr("Próximos días", "Next days"),
            Self::Sun => tr("Amanecer", "Sunrise"),
            Self::Music => tr("Música", "Music"),
            Self::Volume => tr("Volumen", "Volume"),
            Self::System => tr("Estado del PC", "PC status"),
            Self::Cpu => tr("Procesador", "Processor"),
            Self::Memory => tr("Memoria", "Memory"),
            Self::Disk => tr("Disco", "Disk"),
            Self::Network => tr("Internet", "Internet"),
            Self::Battery => tr("Batería", "Battery"),
            Self::Uptime => tr("Tiempo encendido", "Time on"),
            Self::Folders => tr("Carpetas", "Folders"),
            Self::Tools => tr("Herramientas", "Tools"),
            Self::Themes => tr("Temas", "Themes"),
            Self::Note => tr("Nota", "Note"),
            Self::Photo => tr("Foto", "Photo"),
        }
    }

    /// Character of the Windows 11 icon font.
    pub fn icon(self) -> char {
        match self {
            Self::Clock => '\u{E823}',
            Self::Analog => '\u{E917}',
            Self::Date => '\u{E8BF}',
            Self::Calendar => '\u{E787}',
            Self::Countdown => '\u{E916}',
            Self::Weather => '\u{E753}',
            Self::Forecast => '\u{E9D2}',
            Self::Sun => '\u{E706}',
            Self::Music => '\u{E8D6}',
            Self::Volume => '\u{E995}',
            Self::System => '\u{E9D9}',
            Self::Cpu => '\u{E950}',
            Self::Memory => '\u{E964}',
            Self::Disk => '\u{EDA2}',
            Self::Network => '\u{E774}',
            Self::Battery => '\u{E83F}',
            Self::Uptime => '\u{E7E8}',
            Self::Folders => '\u{E8B7}',
            Self::Tools => '\u{E90F}',
            Self::Themes => '\u{E790}',
            Self::Note => '\u{E70B}',
            Self::Photo => '\u{E91B}',
        }
    }

    /// Smallest, usual and largest size, in cells.
    pub fn sizes(self) -> [(u32, u32); 3] {
        match self {
            Self::Clock => [(2, 1), (2, 2), (6, 3)],
            Self::Analog => [(1, 2), (2, 2), (3, 3)],
            Self::Date => [(1, 2), (1, 2), (3, 2)],
            Self::Calendar => [(2, 2), (2, 2), (3, 3)],
            Self::Countdown => [(2, 1), (2, 2), (4, 2)],
            Self::Weather => [(2, 2), (2, 2), (6, 2)],
            Self::Forecast => [(3, 2), (4, 2), (6, 2)],
            Self::Sun => [(2, 1), (2, 1), (4, 1)],
            Self::Music => [(2, 2), (3, 2), (6, 3)],
            Self::Volume => [(2, 1), (3, 1), (6, 1)],
            Self::System => [(2, 2), (3, 2), (6, 2)],
            Self::Cpu | Self::Memory | Self::Disk => [(1, 2), (1, 2), (2, 2)],
            Self::Network | Self::Battery | Self::Uptime => [(2, 1), (2, 1), (4, 1)],
            Self::Folders | Self::Tools => [(2, 1), (3, 1), (6, 1)],
            Self::Themes => [(2, 1), (3, 1), (6, 1)],
            Self::Note => [(2, 1), (2, 2), (6, 3)],
            Self::Photo => [(1, 1), (2, 2), (6, 4)],
        }
    }

    /// Whether it needs to know the user's city.
    pub fn is_weather(self) -> bool {
        matches!(self, Self::Weather | Self::Forecast | Self::Sun)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub kind: Widget,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Card {
    fn touches(&self, o: &Self) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }

    /// Back within what its kind and the grid allow.
    pub fn tidy(&mut self) {
        let [min, _, max] = self.kind.sizes();
        self.w = self.w.clamp(min.0, max.0);
        self.h = self.h.clamp(min.1, max.1);
        self.x = self.x.min(COLUMNS - self.w);
        self.y = self.y.min(200);
    }
}

/// Rows that are taken.
pub fn rows(cards: &[Card]) -> u32 {
    cards.iter().map(|c| c.y + c.h).max().unwrap_or(0)
}

/// Makes room around the card being `held` and pulls everything up. The order
/// of the list does not change.
pub fn settle(cards: &mut [Card], held: Option<usize>) {
    cards.iter_mut().for_each(Card::tidy);
    let mut order: Vec<usize> = (0..cards.len()).collect();
    order.sort_by_key(|&i| (cards[i].y, held != Some(i), cards[i].x));
    let mut done: Vec<Card> = Vec::new();
    for i in order {
        let mut c = cards[i];
        let free = |c: &Card| !done.iter().any(|d| d.touches(c));
        while !free(&c) {
            c.y += 1;
        }
        while c.y > 0 && free(&Card { y: c.y - 1, ..c }) {
            c.y -= 1;
        }
        done.push(c);
        cards[i] = c;
    }
}

/// Puts a new one in the first gap where its usual size fits.
pub fn add(cards: &mut Vec<Card>, kind: Widget) {
    let (w, h) = kind.sizes()[1];
    let spot = |y: u32| (0..=COLUMNS - w).map(move |x| Card { kind, x, y, w, h });
    let free = |c: &Card| !cards.iter().any(|o| o.touches(c));
    if let Some(c) = (0..=rows(cards)).flat_map(spot).find(free) {
        cards.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(cards: &[Card]) {
        for (i, a) in cards.iter().enumerate() {
            assert!(a.x + a.w <= COLUMNS, "{a:?}");
            assert!(cards[..i].iter().all(|b| !a.touches(b)), "{a:?} overlaps in {cards:?}");
            let floats = a.y > 0 && !cards.iter().any(|b| b != a && b.touches(&Card { y: a.y - 1, ..*a }));
            assert!(!floats, "{a:?} floats in {cards:?}");
        }
    }

    #[test]
    fn every_card_fits_wherever_it_is_dropped() {
        let mut all = Vec::new();
        for k in Widget::ALL {
            add(&mut all, k);
        }
        assert_eq!(all.len(), Widget::ALL.len());
        settle(&mut all, None);
        valid(&all);
        for i in 0..all.len() {
            for (x, y) in [(0, 0), (5, 0), (3, 4), (0, 99), (99, 7)] {
                let mut c = all.clone();
                (c[i].x, c[i].y) = (x, y);
                settle(&mut c, Some(i));
                valid(&c);
                let kinds = |l: &[Card]| l.iter().map(|c| c.kind).collect::<Vec<_>>();
                assert_eq!(kinds(&c), kinds(&all), "the list keeps its order");
            }
        }
    }

    #[test]
    fn the_one_being_dragged_pushes_the_others() {
        let mut c = Vec::new();
        add(&mut c, Widget::Clock);
        add(&mut c, Widget::Weather);
        assert_eq!((c[1].x, c[1].y), (2, 0));
        c[1].x = 0;
        settle(&mut c, Some(1));
        assert_eq!(((c[1].x, c[1].y), (c[0].x, c[0].y)), ((0, 0), (0, 2)));
    }

    #[test]
    fn sizes_make_sense() {
        for k in Widget::ALL {
            let [min, usual, max] = k.sizes();
            assert!(min.0 <= usual.0 && usual.0 <= max.0 && max.0 <= COLUMNS, "{k:?}");
            assert!(min.1 <= usual.1 && usual.1 <= max.1, "{k:?}");
            let mut c = Card { kind: k, x: 9, y: 0, w: 99, h: 0 };
            c.tidy();
            assert_eq!((c.w, c.h, c.x), (max.0, min.1, COLUMNS - max.0));
        }
    }
}
