use iced::widget::{column, text, Column};

#[derive(Default)]
struct Void;

#[derive(Debug, Clone, Copy)]
enum Message {}

impl Void {
    fn update(&mut self, _message: Message) {}

    fn view(&self) -> Column<'_, Message> {
        column![text("The Void")]
    }
}

fn main() -> iced::Result {
    iced::run(Void::update, Void::view)
}
