//! `Widths` remembers the measured widths of a fixed set of labels between frames and shapes them again only when a
//! label, size, weight or the window's font family changes. The key is a 64-bit hash of the borrowed labels, so a hit
//! copies nothing; only a miss copies the labels it shapes.
use super::*;
use gpui_kit::FontWeight;
use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash, Hasher},
};

pub struct Widths<const N: usize>(Cell<Option<(u64, [f32; N])>>);
impl<const N: usize> Default for Widths<N> {
    fn default() -> Self {
        Self(Cell::new(None))
    }
}
impl<const N: usize> Widths<N> {
    pub fn get(&self, texts: [(&str, f32, FontWeight); N], w: &Window) -> [f32; N] {
        let style = w.text_style();
        let mut key = DefaultHasher::new();
        style.font_family.hash(&mut key);
        for (text, size, weight) in &texts {
            (text, size.to_bits(), weight.0.to_bits()).hash(&mut key);
        }
        let key = key.finish();
        if let Some((seen, widths)) = self.0.get()
            && seen == key
        {
            return widths;
        }
        let widths = texts.map(|(text, size, weight)| {
            let mut run = style.to_run(text.len());
            run.font.weight = weight;
            f32::from(w.text_system().shape_line(SharedString::from(text.to_owned()), px(size), &[run], None).width)
        });
        self.0.set(Some((key, widths)));
        widths
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;

    #[gpui_kit::test]
    fn widths_measure_again_only_when_a_label_changes(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |_, _| div());
        cx.update(|w, _| {
            let widths = Widths::<2>::default();
            let label = |text: &'static str| (text, 13., FontWeight::NORMAL);
            let first = widths.get([label("List"), label("Grid")], w);
            assert_eq!(widths.get([label("List"), label("Grid")], w), first);
            let longer = widths.get([label("List"), label("Grid view")], w);
            assert_eq!(longer[0], first[0]);
            assert!(longer[1] > first[1], "{first:?} {longer:?}");
        });
    }
}
