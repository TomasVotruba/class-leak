<?php

function demo(string $type): array
{
    return ['Demo\\InString', "Demo\\Transport\\{$type}Transport"];
}
