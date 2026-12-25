//! Small shared helpers over zbus (the crate's single D-Bus stack).

use zbus::names::BusName;
use zbus::Connection;

/// A plain dynamic proxy (property caching stays lazy, so creation costs no round trip).
pub(crate) async fn proxy<'a, P>(
    conn: &Connection,
    destination: &'a str,
    path: P,
    interface: &'a str,
) -> zbus::Result<zbus::Proxy<'a>>
where
    P: TryInto<zvariant::ObjectPath<'a>>,
    P::Error: Into<zbus::Error>,
{
    zbus::Proxy::new(conn, destination, path, interface).await
}

/// Whether `name` currently has an owner on the bus.
pub(crate) async fn name_has_owner(conn: &Connection, name: &str) -> bool {
    let Ok(dbus) = zbus::fdo::DBusProxy::new(conn).await else { return false };
    let Ok(bus_name) = BusName::try_from(name) else { return false };
    dbus.name_has_owner(bus_name).await.unwrap_or(false)
}

/// Whether `name` is running or D-Bus activatable (the bus would start it on first call).
pub(crate) async fn name_available(conn: &Connection, name: &str) -> bool {
    if name_has_owner(conn, name).await {
        return true;
    }
    let Ok(dbus) = zbus::fdo::DBusProxy::new(conn).await else { return false };
    match dbus.list_activatable_names().await {
        Ok(names) => names.iter().any(|n| n.as_str() == name),
        Err(_) => false,
    }
}
