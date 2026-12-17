*** Comments ***
Not part of the regular suite: reads 12 pages in virtual time, syncs, and leaves the UART log
(with every sync frame as hex) in ${UART_LOG} for e2e/README.md's simulator-to-BookOrbit test.
Run, from firmware/:  renode-test --variable UART_LOG:/abs/path/uart.log renode/export_frames.robot
(EN04 pin map and flash layout: add --variable BOARD:en04 after cargo build-sim-en04.)

*** Settings ***
Test Setup          Start SyncMark
Test Teardown       Test Teardown
Resource            ${RENODEKEYWORDS}

*** Variables ***
${BOARD}            dk
&{RESC}             dk=syncmark.resc    en04=syncmark-en04.resc
${UART}             sysbus.uart0
${UART_LOG}         ${CURDIR}/../target/sim-uart.log
${HOLD}             0.1
${READ}             20

*** Keywords ***
Start SyncMark
    Execute Command                 include @${CURDIR}/${RESC}[${BOARD}]
    Execute Command                 ${UART} CreateFileBackend @${UART_LOG} true
    Create Terminal Tester          ${UART}    defaultPauseEmulation=True
    Wait For Line On Uart           restored:    timeout=5

Click
    [Arguments]    ${button}    ${hold}=${HOLD}
    Execute Command                 gpio0.${button} Press
    Execute Command                 emulation RunFor "${hold}"
    Execute Command                 gpio0.${button} Release

*** Test Cases ***
Read Twelve Pages And Sync
    FOR    ${page}    IN RANGE    2    14
        Execute Command             emulation RunFor "${READ}"
        Click                       button_up
        Wait For Line On Uart       up: page ${page} slot 1    timeout=5
    END
    Execute Command                 emulation RunFor "${READ}"
    Click                           button_sync
    Wait For Line On Uart           sync: 13 events    timeout=5
    Wait For Line On Uart           acked: page 13 slot 1 sync synced pending 0    timeout=5
