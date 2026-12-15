; Copy a DOS-path drop file to the persistent drive and append one saved byte.
bits 16
cpu 8086
org 0x100

    xor cx, cx
    mov cl, [0x80]
    mov bx, cx
    mov byte [0x81 + bx], 0
    mov si, 0x81
.skip_space:
    cmp byte [si], ' '
    jne .open
    inc si
    jmp .skip_space
.open:
    mov dx, si
    mov ax, 0x3d00
    int 0x21
    jc failure
    mov bx, ax
    mov dx, buffer
    mov cx, 512
    mov ah, 0x3f
    int 0x21
    jc failure
    mov si, ax
    mov ah, 0x3e
    int 0x21
    mov dx, observed
    mov ah, 0x3c
    xor cx, cx
    int 0x21
    jc failure
    mov bx, ax
    mov dx, buffer
    mov cx, si
    mov ah, 0x40
    int 0x21
    jc failure
    mov ah, 0x3e
    int 0x21
    mov dx, saved
    mov ax, 0x3d02
    int 0x21
    jnc seek
    cmp ax, 2
    jne failure
    mov ah, 0x3c
    xor cx, cx
    int 0x21
    jc failure
seek:
    mov bx, ax
    mov ax, 0x4202
    xor cx, cx
    xor dx, dx
    int 0x21
    jc failure
    mov dx, marker
    mov cx, 1
    mov ah, 0x40
    int 0x21
    jc failure
    mov ah, 0x3e
    int 0x21
    mov ax, 0x4c00
    int 0x21
failure:
    mov ax, 0x4c01
    int 0x21

observed: db 'SEEN.SYS', 0
saved: db 'SAVED.DAT', 0
marker: db '+'
buffer: times 512 db 0
