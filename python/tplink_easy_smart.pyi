"""Blocking access to TP-Link Easy Smart switches."""

from typing import Literal, final

type Speed = Literal["auto", "10-half", "10-full", "100-half", "100-full", "1000-full"]
type Priority = Literal["high", "middle", "low"]

class EasySmartError(Exception):
    """Base class for failures while talking to a switch."""

class SwitchTimeoutError(EasySmartError):
    """The switch did not answer. No change was sent."""

class LoginError(EasySmartError):
    """The switch refused the login, usually because of the credentials."""

class UnconfirmedError(EasySmartError):
    """The change or action was sent but may or may not have been applied.

    Call Switch.read() to find out. Nothing is ever sent again automatically.
    """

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
    number: int
    enabled: bool | None
    speed: str
    """Configured Speed, or "unknown-N"."""
    flow_control: bool | None
    link: str
    """"down", a Speed, or "unknown-N"."""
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
    """One poll. None means the switch does not have the feature."""

    info: SwitchInfo
    ports: list[Port]
    counters: list[Counters] | None
    poe_budget: PoeBudget | None
    poe_ports: list[PoePort] | None
    poe_recovery_enabled: bool | None
    poe_recovery_ports: list[PoeRecoveryPort] | None
    led: bool | None

@final
class CableResult:
    port: int
    condition: str
    distance: int | None
    """Raw value from the switch. Its unit is not confirmed."""

@final
class Switch:
    """Settings for one switch. Holds no open socket or session."""

    def __init__(
        self,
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
    ) -> None: ...
    def read(self) -> Snapshot: ...
    def set_port(
        self,
        port: int,
        *,
        enabled: bool | None = None,
        speed: Speed | None = None,
        flow_control: bool | None = None,
    ) -> None: ...
    def set_poe_port(
        self,
        port: int,
        *,
        enabled: bool | None = None,
        priority: Priority | None = None,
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
    ) -> None: ...
    def set_led(self, enabled: bool) -> None: ...
    def restart(self, *, save: bool) -> None: ...
    def clear_counters(self) -> None: ...
    def cable_test(self, port: int) -> CableResult: ...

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
