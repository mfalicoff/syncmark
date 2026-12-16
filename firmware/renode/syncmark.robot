*** Comments ***
SyncMark firmware (sim build) on Renode's nRF52840.
Build first, from firmware/:  cargo build-sim
Run, from firmware/:          renode-test renode/syncmark.robot

Buttons are pressed and held in virtual time (emulation RunFor), so the tests do not depend on
how fast the host runs. Every wait pauses the emulation when its line appears.

*** Settings ***
Test Setup          Start SyncMark
Test Teardown       Test Teardown
Resource            ${RENODEKEYWORDS}

*** Variables ***
${UART}             sysbus.uart0
# Long enough to log a page event (they are counted in whole seconds), short of auto-repeat.
${HOLD}             0.1
${BETWEEN}          1.1

*** Keywords ***
Start SyncMark
    Execute Command                 include @${CURDIR}/syncmark.resc
    Create Terminal Tester          ${UART}    defaultPauseEmulation=True
    Wait For Line On Uart           restored:    timeout=5

Click
    [Arguments]    ${button}    ${hold}=${HOLD}
    Execute Command                 gpio0.${button} Press
    Execute Command                 emulation RunFor "${hold}"
    Execute Command                 gpio0.${button} Release

Turn Up
    [Arguments]    ${page}
    Execute Command                 emulation RunFor "${BETWEEN}"
    Click                           button_up
    Wait For Line On Uart           up: page ${page} slot 1    timeout=5

*** Test Cases ***
Pressing Up Five Times Shows Page Six
    FOR    ${page}    IN RANGE    2    6
        Turn Up    ${page}
    END
    Execute Command                 emulation RunFor "${BETWEEN}"
    Click                           button_up
    Wait For Line On Uart           up: page 6 slot 1 sync idle pending 5    timeout=5

Holding Up Repeats
    Execute Command                 emulation RunFor "${BETWEEN}"
    # 600 ms delay, then every 200 ms: the press and 4 repeats (600, 800, 1000, 1200 ms) in 1.25 s.
    Click                           button_up    hold=1.25
    Wait For Line On Uart           up: page 6 slot 1    timeout=5
    Execute Command                 emulation RunFor "1"
    Should Not Be On Uart           up: page 7    timeout=0

Long Press On Sync Switches Slot
    Turn Up    2
    Execute Command                 emulation RunFor "${BETWEEN}"
    Click                           button_sync    hold=1.5
    Wait For Line On Uart           next-slot: page 1 slot 2    timeout=5
    Click                           button_slot
    Wait For Line On Uart           next-slot: page 1 slot 3    timeout=5

Sync Sends Frames And The Ack Clears Pending Events
    Turn Up    2
    Turn Up    3
    Execute Command                 emulation RunFor "${BETWEEN}"
    Click                           button_sync
    Wait For Line On Uart           sync: 3 events    timeout=5
    # Status frame: version 2, kind 1, slot 0, pages 3,1,1,1 (little endian), then now_s.
    Wait For Line On Uart           frame 0 (22 bytes) 0201000300010001000100    timeout=5
    Wait For Line On Uart           frame 1 (36 bytes) 020203    timeout=5
    Wait For Line On Uart           acked: page 3 slot 1 sync synced pending 0    timeout=5

Refresh Is Full After Five Partials
    Wait For Line On Uart           display: full refresh    timeout=5
    FOR    ${page}    IN RANGE    2    7
        Turn Up    ${page}
        Wait For Line On Uart       display: partial refresh    timeout=5
    END
    Turn Up    7
    Wait For Line On Uart           display: full refresh    timeout=5

State Survives A Reset
    Turn Up    2
    Turn Up    3
    Turn Up    4
    Execute Command                 emulation RunFor "0.5"
    # Reloads the ELF and restarts the CPU; the storage pages are outside the ELF and stay.
    Execute Command                 machine Reset
    Wait For Line On Uart           restored: saved state (page 4 slot 1, 3 events    timeout=5

Holding Up And Down Enters Pairing Mode
    Turn Up    2
    Execute Command                 emulation RunFor "${BETWEEN}"
    Execute Command                 gpio0.button_up Press
    Execute Command                 emulation RunFor "0.2"
    Execute Command                 gpio0.button_down Press
    Execute Command                 emulation RunFor "5.5"
    Execute Command                 gpio0.button_down Release
    Execute Command                 gpio0.button_up Release
    # The chord's own presses turn the page up and back down (page 2 again), with no repeats.
    Wait For Line On Uart           down: page 2 slot 1    timeout=5
    Wait For Line On Uart           pair: bond cleared, pairing mode    timeout=5
    Wait For Line On Uart           sim link: pairing passkey 123456    timeout=5
    Wait For Line On Uart           display: partial refresh    timeout=5
    Wait For Line On Uart           sim link: no radio, pairing failed    timeout=5
    Should Not Be On Uart           up: page 4    timeout=0
