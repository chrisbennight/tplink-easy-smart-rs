"""Blocking access to TP-Link Easy Smart switches."""

from typing import Literal, Self, final

type _Speed = Literal["auto", "10-half", "10-full", "100-half", "100-full", "1000-full"]
type _Priority = Literal["high", "middle", "low"]

class EasySmartError(Exception):
    """Base class for failures while talking to a switch."""

class SwitchTimeoutError(EasySmartError):
    """The switch did not answer in time. A change that raises this was never sent."""

class LoginError(EasySmartError):
    """The switch refused the login, usually because of the credentials.

    Reads in a tokenless session do not test the password. Use
    Switch.check_login() there.
    """

class UnconfirmedError(EasySmartError):
    """The change or action was sent but may or may not have been applied.

    Call Switch.read() to find out. Nothing is ever sent again automatically.
    """

    status: int | None
    """Code from a switch that refused the change or the read that checks it.
    None when no usable answer arrived."""

@final
class SwitchInfo:
    """Identity and addressing. None means the switch did not report the field."""

    mac: str
    address: str
    netmask: str | None
    gateway: str | None
    dhcp: bool | None
    model: str | None
    name: str | None
    hardware: str | None
    firmware: str | None

@final
class Port:
    port: int
    enabled: bool | None
    speed: str
    """Configured setting, as accepted by set_port, or "unknown-N"."""
    flow_control: bool | None
    link: str
    """"down", a speed, or "unknown-N"."""
    link_mbps: int | None
    """None when the link is down or its code is unknown."""
    flow_control_active: bool | None

@final
class Counters:
    """Packet counts, not bytes. Each is 32 bits and can wrap."""

    port: int
    tx_good: int
    tx_bad: int
    rx_good: int
    rx_bad: int

@final
class PoeBudget:
    limit_w: float
    minimum_w: float
    maximum_w: float
    used_w: float
    remaining_w: float

@final
class PoePort:
    port: int
    enabled: bool | None
    priority: str
    """"high", "middle", "low" or "unknown-N"."""
    limit_w: float | Literal["auto"] | None
    """None for an unknown limit code."""
    status: str
    """"off", "starting", "supplying", "overload", "short-circuit",
    "nonstandard-device", "high-voltage", "low-voltage", "hardware-fault",
    "overtemperature" or "unknown-N"."""
    power_w: float
    current_ma: int
    voltage_v: float
    device_class: int | None

@final
class PoeRecoveryPort:
    port: int
    enabled: bool | None
    target: str | None
    startup_s: int
    interval_s: int
    failure_threshold: int
    break_s: int
    failures: int
    reboots: int
    total_pings: int

@final
class Snapshot:
    """One poll. None means the switch lacks the feature or sent an unknown code."""

    info: SwitchInfo
    ports: list[Port]
    counters: list[Counters] | None
    poe_budget: PoeBudget | None
    poe_ports: list[PoePort] | None
    poe_recovery_enabled: bool | None
    poe_recovery_ports: list[PoeRecoveryPort] | None
    poe_extended: dict[int, bool | None] | None
    """Extended range by port number."""
    led: bool | None

@final
class CableResult:
    port: int
    condition: str
    """"no-result", "normal", "open", "short", "open-and-short",
    "cross-cable" or "unknown-N"."""
    distance: int | None
    """Raw value from the switch. Its unit is not confirmed."""

@final
class Switch:
    """Settings for one switch. Holds no open socket or session.

    The first read finds out which optional tables the switch has, which can
    take longer. Later reads skip the missing ones. Create a new Switch to
    look again. Calls block and take turns within the process.
    """

    def __new__(
        cls,
        address: str,
        mac: str,
        *,
        interface: str,
        interface_mac: str,
        static_key: bytes,
        username: str,
        password: str,
        session: Literal["static", "token", "tokenless"],
        offer: Literal["go-short", "fixed-short", "fixed-long"] | None = None,
        timeout: float = 3.0,
        port: int = 29808,
        local_port: int = 29809,
    ) -> Self:
        """Pass an offer with token and tokenless sessions only. MAC addresses
        use colons. The timeout is in seconds and applies to each request."""

    def check_login(self) -> None:
        """Test the credentials without changing anything.

        Raises LoginError if the switch refuses them.
        """

    def read(self) -> Snapshot: ...
    def set_port(
        self,
        port: int,
        *,
        enabled: bool | None = None,
        speed: _Speed | None = None,
        flow_control: bool | None = None,
    ) -> None:
        """Omitted settings stay as the switch reported them, except that a fixed
        speed below 1000 turns flow control off. A switch may drop flow control
        at those speeds, which raises UnconfirmedError."""

    def set_poe_port(
        self,
        port: int,
        *,
        enabled: bool | None = None,
        priority: _Priority | None = None,
        limit_w: float | Literal["auto"] | None = None,
    ) -> None: ...
    def set_poe_budget(self, limit_w: float) -> None: ...
    def set_poe_recovery(self, enabled: bool) -> None: ...
    def set_poe_recovery_port(
        self,
        port: int,
        *,
        enabled: bool | None = None,
        target: str | None = None,
        startup_s: int | None = None,
        interval_s: int | None = None,
        failure_threshold: int | None = None,
        break_s: int | None = None,
    ) -> None:
        """Use the target "0.0.0.0" to clear it while recovery is off."""

    def set_poe_extended(self, port: int, enabled: bool) -> None: ...
    def set_led(self, enabled: bool) -> None: ...
    def restart(self, *, save: bool) -> None:
        """Restart, either saving the current settings first or not."""

    def clear_counters(self) -> None: ...
    def cable_test(self, port: int) -> CableResult:
        """Test one port. Its link can drop, and the call can take 7 seconds."""


def discover(
    interface: str,
    interface_mac: str,
    static_key: bytes,
    broadcast: str,
    *,
    window: float = 3.0,
    port: int = 29808,
    local_port: int = 29809,
) -> list[SwitchInfo]: ...
