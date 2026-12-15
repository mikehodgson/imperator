; Original DOSBox integration fixture. Assemble with -DFOSSIL=1 for INT 14h.
bits 16
cpu 8086
org 0x100

%ifndef COM
    %define COM 1
%endif

start:
%ifdef FOSSIL
    xor ax, ax
    mov es, ax
    xor di, di
    mov dx, 0xff
    mov ah, 4
    int 0x14
    cmp ax, 0x1954
    jne failure
    xor al, al
    mov ah, 4
    mov dx, COM - 1
    int 0x14
    cmp ax, 0x1954
    jne failure
%else
    ; Read the UART base from the BIOS data area and configure 38400 8N1.
    mov ax, 0x40
    mov es, ax
    mov dx, [es:(COM - 1) * 2]
    test dx, dx
    jz failure
    mov [base], dx
    add dx, 3
    mov al, 0x80
    out dx, al
    mov dx, [base]
    mov al, 3
    out dx, al
    inc dx
    xor al, al
    out dx, al
    inc dx
    mov al, 7
    out dx, al
    inc dx
    mov al, 3
    out dx, al
    inc dx
    out dx, al
%endif
    call status
    test al, 0x80
    jz failure
    mov si, ready
announce:
    lodsb
    test al, al
    jz exchange
    call send
    jmp announce

exchange:
    call receive
    cmp al, '!'
    je success
    cmp al, '~'
    jne echo
    call send
wait_for_carrier_loss:
    call status
    test al, 0x80
    jnz wait_for_carrier_loss
success:
%ifdef FOSSIL
    mov dx, COM - 1
    mov ax, 0x0500
    int 0x14
%endif
    mov ah, 0x3c
    xor cx, cx
    mov dx, result
    int 0x21
    jc failure
    mov bx, ax
    mov ah, 0x3e
    int 0x21
    mov ax, 0x4c00
    int 0x21
echo:
    call send
    jmp exchange
failure:
    mov ax, 0x4c01
    int 0x21

status:
%ifdef FOSSIL
    mov dx, COM - 1
    mov ax, 0x0300
    int 0x14
%else
    mov dx, [base]
    add dx, 6
    in al, dx
%endif
    ret

send:
%ifdef FOSSIL
    mov dx, COM - 1
    mov ah, 1
    int 0x14
%else
    push ax
    mov dx, [base]
    add dx, 5
.wait:
    in al, dx
    test al, 0x20
    jz .wait
    mov dx, [base]
    pop ax
    out dx, al
%endif
    ret

receive:
%ifdef FOSSIL
    mov dx, COM - 1
    mov ax, 0x0200
    int 0x14
%else
    mov dx, [base]
    add dx, 5
.wait:
    in al, dx
    test al, 1
    jz .wait
    mov dx, [base]
    in al, dx
%endif
    ret

base: dw 0
ready: db 'SERIAL-READY', 0
result: db 'CARRIER.OK', 0
