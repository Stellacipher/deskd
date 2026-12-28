//! Answers BlueZ's questions while devices pair.

use deskd_ui::dbus::path;
use deskd_ui::glib::variant::{ToVariant, Variant};
use deskd_ui::{gio, glib};

use crate::bluez::SERVICE;

const PATH: &str = "/org/deskd/bluetooth";
const INTERFACE: &str = "org.bluez.Agent1";
const XML: &str = "<node><interface name='org.bluez.Agent1'>
<method name='Release'/><method name='Cancel'/>
<method name='RequestPinCode'><arg type='o' direction='in'/><arg type='s' direction='out'/></method>
<method name='DisplayPinCode'><arg type='o' direction='in'/><arg type='s' direction='in'/></method>
<method name='RequestPasskey'><arg type='o' direction='in'/><arg type='u' direction='out'/></method>
<method name='DisplayPasskey'><arg type='o' direction='in'/><arg type='u' direction='in'/><arg type='q' direction='in'/></method>
<method name='RequestConfirmation'><arg type='o' direction='in'/><arg type='u' direction='in'/></method>
<method name='RequestAuthorization'><arg type='o' direction='in'/></method>
<method name='AuthorizeService'><arg type='o' direction='in'/><arg type='s' direction='in'/></method>
</interface></node>";

/// A call that BlueZ waits for. Refused if dropped.
pub struct Call(Option<gio::DBusMethodInvocation>);

impl Call {
    pub fn answer(mut self, value: Option<&Variant>) {
        if let Some(call) = self.0.take() {
            call.return_value(value);
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        if let Some(call) = self.0.take() {
            call.return_dbus_error("org.bluez.Error.Rejected", "Rejected");
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    /// Show a code to type on the device.
    Show(String),
    /// Ask for a code, which can have letters.
    Code,
    /// Ask for a number.
    Number,
    /// Whether the device shows the same number.
    Same(u32),
    Pair,
    Connect,
}

pub enum Event {
    Asked(String, Question, Call),
    /// The last question doesn't matter anymore.
    Ended,
    /// BlueZ dropped this agent.
    Released,
}

/// Takes questions as long as it exists.
pub struct Agent {
    bus: gio::DBusConnection,
    id: Option<gio::RegistrationId>,
}

impl Agent {
    pub async fn new(handle: impl Fn(Event) + Clone + 'static) -> Result<Self, glib::Error> {
        let bus = gio::bus_get_future(gio::BusType::System).await?;
        let info = gio::DBusNodeInfo::for_xml(XML)?;
        let interface = info.lookup_interface(INTERFACE).expect("it is in there");
        let id = bus
            .register_object(PATH, &interface)
            .method_call(move |_, sender, _, _, method, arguments, call| {
                let sender = sender.map(str::to_owned);
                let (method, call) = (method.to_owned(), Call(Some(call)));
                let handle = handle.clone();
                glib::spawn_future_local(async move {
                    // Only BlueZ may ask. The call is refused if this returns early.
                    if sender.is_some() && sender == SERVICE.owner().await {
                        take(&method, &arguments, call, handle);
                    }
                });
            })
            .build()?;
        // From here on, dropping it takes everything back.
        let agent = Self { bus, id: Some(id) };
        let arguments = Variant::tuple_from_iter([path(PATH), "KeyboardDisplay".to_variant()]);
        call("RegisterAgent", &arguments).await?;
        call(
            "RequestDefaultAgent",
            &Variant::tuple_from_iter([path(PATH)]),
        )
        .await?;
        Ok(agent)
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let _ = self.bus.unregister_object(id);
        }
        glib::spawn_future_local(async {
            let _ = call("UnregisterAgent", &Variant::tuple_from_iter([path(PATH)])).await;
        });
    }
}

async fn call(method: &str, arguments: &Variant) -> Result<(), glib::Error> {
    let interface = "org.bluez.AgentManager1";
    let answer = SERVICE.call("/org/bluez", interface, method, Some(arguments), -1);
    answer.await.map(|_| ())
}

/// GLib has checked the arguments' types.
fn take(method: &str, arguments: &Variant, call: Call, handle: impl Fn(Event)) {
    if matches!(method, "Release" | "Cancel") {
        call.answer(None);
        handle(if method == "Cancel" {
            Event::Ended
        } else {
            Event::Released
        });
        return;
    }
    let device = arguments.child_value(0);
    let device = device.str().unwrap_or_default().to_owned();
    let number = || arguments.child_value(1).get::<u32>().unwrap_or(0);
    let question = match method {
        "DisplayPinCode" => Question::Show(
            arguments
                .child_value(1)
                .str()
                .unwrap_or_default()
                .to_owned(),
        ),
        "DisplayPasskey" => Question::Show(format!("{:06}", number())),
        "RequestPinCode" => Question::Code,
        "RequestPasskey" => Question::Number,
        "RequestConfirmation" => Question::Same(number()),
        "RequestAuthorization" => Question::Pair,
        "AuthorizeService" => Question::Connect,
        _ => return,
    };
    handle(Event::Asked(device, question, call));
}
