//! Read packet counters from one switch, then change a setting and confirm it.
//! Replace the addresses and login with your own before running it.
use std::{env, error::Error, time::Duration};
use tplink_easy_smart::{
    Reading, Record,
    client::{Client, Device, Session},
    switching::Change,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let wait = Duration::from_secs(3);
    let key = env::var("EASY_SMART_KEY")?;

    // The address and MAC of this computer's interface facing the switch.
    let interface = "192.0.2.20:29809".parse()?;
    let mut client = Client::bind(interface, [2, 0, 0, 0, 0, 1], key.as_bytes())?;

    let switch = Device {
        address: "192.0.2.10:29808".parse()?,
        mac: [2, 0, 0, 0, 0, 2],
    };
    let mut session =
        Session::login(&mut client, switch, c"admin", c"example-password", wait).await?;

    // Record type 4000 holds the packet counters, one row per port.
    let counters = Record {
        kind: 0x4000,
        value: &[],
    };
    let packet = session.read(&mut client, &[counters], wait).await?;
    for record in packet.reply()?.records {
        if let Reading::Ethernet {
            port,
            tx_good,
            rx_good,
            rx_bad,
            ..
        } = record.reading()?
        {
            println!("port {port}: {tx_good} sent, {rx_good} received, {rx_bad} bad");
        }
    }

    // Send one change, read it back, and fail unless the switch reports it.
    let change = Change::loop_prevention(true);
    let (records, readback) = (change.records(), [change.selector()]);
    session
        .change(&mut client, &records, &readback, wait, |reply| {
            change.matches(reply)
        })
        .await?;
    println!("loop prevention is on");
    Ok(())
}
